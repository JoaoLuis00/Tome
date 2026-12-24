use super::{
    AppState, ResearchServices, delete_json, get_json, patch_json, post_empty, post_json, put_json,
    router, sample_provider, stock,
};
use crate::app::storage::Store;
use crate::domain::research::{
    AssetThesis, BiotechFinancials, ClinicalTrial, Conviction, FilingCategory, SecFiling,
    SecFilingDocument, ThesisStance,
};
use crate::ids::ClinicalTrialId;
use crate::market_data::{AssetFundamentals, QuoteSummary};
use crate::research_data::{
    FilingsProvider, FilingsSyncResult, MockResearchProvider, NoopAnalystRatingsProvider,
    XbrlFinancialsProvider, XbrlFinancialsSnapshot,
};
use axum::http::StatusCode;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::dec;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn research_thesis_notes_analyst_ratings_overview_and_settings_work() {
    let store = Store::open_in_memory().unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    let mut fundamentals = AssetFundamentals::empty("VKTX", Utc::now());
    fundamentals.target_low = Some(dec!(70));
    fundamentals.target_mean = Some(dec!(98.50));
    fundamentals.target_median = Some(dec!(95));
    fundamentals.target_high = Some(dec!(125));
    fundamentals.recommendation_key = Some("strong_buy".into());
    fundamentals.recommendation_mean = Some(dec!(1.4));
    fundamentals.analyst_count = Some(14);
    store
        .upsert_cached_fundamentals("VKTX", &fundamentals)
        .unwrap();

    let app = router(AppState::new(
        store,
        sample_provider().with_fundamentals(aid, fundamentals),
        Duration::minutes(15),
    ));

    let (st, empty) = get_json(&app, &format!("/api/assets/{aid}/thesis")).await;
    assert_eq!(st, StatusCode::OK);
    assert!(empty["thesis"].is_null());
    assert_eq!(put_json(&app, &format!("/api/assets/{aid}/thesis"), json!({ "stance": "bullish", "conviction": "high", "fair_value": "-5", "body_md": "bad" })).await.0, StatusCode::BAD_REQUEST);

    let (st, saved) = put_json(&app, &format!("/api/assets/{aid}/thesis"), json!({ "stance": "bullish", "conviction": "high", "fair_value": "110.00", "body_md": "## Bull Case\nBest-in-class oral GLP-1." })).await;
    assert_eq!(
        (st, saved["stance"].as_str(), saved["fair_value"].as_str()),
        (StatusCode::OK, Some("bullish"), Some("110.00"))
    );

    let (st, note) = post_json(&app, &format!("/api/assets/{aid}/notes"), json!({ "note_date": "2026-03-10", "category": "trial_data", "title": "Oral Phase 2 topline", "body_md": "Clean tolerability profile." })).await;
    assert_eq!(st, StatusCode::CREATED);
    let note_id = note["id"].as_str().unwrap();
    let (st, updated) = patch_json(
        &app,
        &format!("/api/notes/{note_id}"),
        json!({ "title": "Oral Phase 2 topline (updated)" }),
    )
    .await;
    assert_eq!(
        (st, updated["title"].as_str()),
        (StatusCode::OK, Some("Oral Phase 2 topline (updated)"))
    );
    let (st, filtered) = get_json(&app, &format!("/api/assets/{aid}/notes?category=filing")).await;
    assert_eq!(
        (st, filtered.as_array().unwrap().len()),
        (StatusCode::OK, 0)
    );

    let (st, rating) = post_json(&app, &format!("/api/assets/{aid}/analyst-ratings"), json!({ "firm": "Goldman Sachs", "rating": "Buy", "action": "initiated", "price_target": "115", "rating_date": "2026-03-12", "notes": "Obesity pipeline catalyst" })).await;
    assert_eq!(
        (st, rating["source"].as_str()),
        (StatusCode::CREATED, Some("manual"))
    );
    let rating_id = rating["id"].as_str().unwrap();

    let (st, ov) = get_json(&app, "/api/research/overview").await;
    assert_eq!(
        (
            st,
            ov.as_array().unwrap().len(),
            ov[0]["asset"]["ticker"].as_str(),
            ov[0]["note_count"].as_u64(),
            ov[0]["analyst_rating_count"].as_u64(),
            ov[0]["fundamentals"]["target_mean"].as_str()
        ),
        (
            StatusCode::OK,
            1,
            Some("VKTX"),
            Some(1),
            Some(1),
            Some("98.50")
        )
    );

    assert_eq!(
        delete_json(&app, &format!("/api/notes/{note_id}")).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        delete_json(&app, &format!("/api/analyst-ratings/{rating_id}"))
            .await
            .0,
        StatusCode::NO_CONTENT
    );

    assert_eq!(
        put_json(
            &app,
            "/api/settings",
            json!({ "sec_user_agent": "no-email-here" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (st, s) = put_json(&app, "/api/settings", json!({ "sec_user_agent": "TomeResearch analyst@example.com", "openfigi_api_key": "secret-token-9876" })).await;
    assert_eq!(
        (
            st,
            s["sec_user_agent"]["value"].as_str(),
            s["openfigi_api_key"]["value"].as_str(),
            s["openfigi_api_key"]["is_set"].as_bool()
        ),
        (
            StatusCode::OK,
            Some("TomeResearch analyst@example.com"),
            Some("****9876"),
            Some(true)
        )
    );
    let (st, s2) = put_json(
        &app,
        "/api/settings",
        json!({ "openfigi_api_key": "****9876" }),
    )
    .await;
    assert_eq!(
        (st, s2["openfigi_api_key"]["value"].as_str()),
        (StatusCode::OK, Some("****9876"))
    );
}

#[tokio::test]
async fn sec_filings_runway_overrides_and_biotech_matrix_end_to_end() {
    let store = Store::open_in_memory().unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    let mk_sec =
        |acc: &str, form: &str, cat: FilingCategory, date, rpt, doc: &str, desc: &str| SecFiling {
            asset_id: aid,
            accession_number: acc.into(),
            form_type: form.into(),
            category: cat,
            filing_date: date,
            report_date: rpt,
            primary_document: Some(doc.into()),
            description: Some(desc.into()),
            sec_url: format!(
                "https://www.sec.gov/Archives/edgar/data/1607678/{}/{doc}",
                acc.replace('-', "")
            ),
            source: "mock_sec".into(),
            items: Vec::new(),
        };
    let mock_sec = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_filings(
                aid,
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics, Inc.".into()),
                    filings: vec![
                        mk_sec(
                            "0001607678-26-000015",
                            "S-3ASR",
                            FilingCategory::Dilution,
                            NaiveDate::from_ymd_opt(2026, 5, 2).unwrap(),
                            None,
                            "s3asr.htm",
                            "Automatic shelf",
                        ),
                        mk_sec(
                            "0001607678-26-000010",
                            "10-Q",
                            FilingCategory::Financial,
                            NaiveDate::from_ymd_opt(2026, 4, 28).unwrap(),
                            NaiveDate::from_ymd_opt(2026, 3, 31),
                            "q1.htm",
                            "Form 10-Q",
                        ),
                    ],
                },
            )
            .with_xbrl(
                aid,
                XbrlFinancialsSnapshot {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics, Inc.".into()),
                    reporting_currency: "USD".into(),
                    cash_and_equivalents: Some(dec!(100_000_000)),
                    marketable_securities: Some(dec!(200_000_000)),
                    total_debt: Some(dec!(50_000_000)),
                    quarterly_operating_burn: Some(dec!(60_000_000)),
                    rd_expense_ttm: Some(dec!(180_000_000)),
                    shares_outstanding: Some(dec!(110_000_000)),
                    shares_1y_ago: Some(dec!(100_000_000)),
                    shares_3y_ago: Some(dec!(80_000_000)),
                    period_end_date: Some(Utc::now().date_naive()),
                },
            ),
    );
    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock_sec) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock_sec) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock_sec)
            as Arc<dyn crate::research_data::ClinicalTrialsProvider>,
        institutional_holdings: mock_sec
            as Arc<dyn crate::research_data::InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };
    let app = router(
        AppState::new(store, sample_provider(), Duration::minutes(15))
            .with_research_services(services),
    );

    assert_eq!(
        post_empty(&app, &format!("/api/assets/{aid}/filings/sync"))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        put_json(
            &app,
            "/api/settings",
            json!({ "sec_user_agent": "TomeResearch test@example.com" })
        )
        .await
        .0,
        StatusCode::OK
    );

    let (st, synced) = post_empty(&app, &format!("/api/assets/{aid}/filings/sync")).await;
    assert_eq!(
        (
            st,
            synced["cik"].as_str(),
            synced["total_filings"].as_u64(),
            synced["new_filings"].as_u64()
        ),
        (StatusCode::OK, Some("0001607678"), Some(2), Some(2))
    );
    let (st, resynced) = post_empty(&app, &format!("/api/assets/{aid}/filings/sync")).await;
    assert_eq!(
        (st, resynced["new_filings"].as_u64()),
        (StatusCode::OK, Some(0))
    );

    let (st, dilution) = get_json(
        &app,
        &format!("/api/assets/{aid}/filings?category=dilution"),
    )
    .await;
    assert_eq!(
        (
            st,
            dilution["filings"].as_array().unwrap().len(),
            dilution["filings"][0]["form_type"].as_str()
        ),
        (StatusCode::OK, 1, Some("S-3ASR"))
    );

    let (st, rw) = post_empty(&app, &format!("/api/assets/{aid}/runway/sync")).await;
    assert_eq!(
        (
            st,
            rw["summary"]["total_cash"].as_str(),
            rw["summary"]["net_cash"].as_str(),
            rw["summary"]["runway_months"].as_str(),
            rw["summary"]["reported_runway_months"].as_str(),
            rw["summary"]["tier"].as_str(),
            rw["summary"]["dilution_1y_pct"].as_str()
        ),
        (
            StatusCode::OK,
            Some("300000000"),
            Some("250000000"),
            Some("15.0"),
            Some("15.0"),
            Some("watch"),
            Some("10.00")
        )
    );

    let (st, ov) = put_json(&app, &format!("/api/assets/{aid}/runway"), json!({ "override_cash": "600000000", "stated_runway_note": "Cash into 2029", "shelf_atm_notes": "$500M S-3ASR" })).await;
    assert_eq!(
        (
            st,
            ov["summary"]["cash_is_override"].as_bool(),
            ov["summary"]["runway_months"].as_str(),
            ov["summary"]["tier"].as_str()
        ),
        (StatusCode::OK, Some(true), Some("30.0"), Some("healthy"))
    );

    let (st, after) = post_empty(&app, &format!("/api/assets/{aid}/runway/sync")).await;
    assert_eq!(
        (
            st,
            after["summary"]["cash_is_override"].as_bool(),
            after["summary"]["total_cash"].as_str(),
            after["financials"]["stated_runway_note"].as_str()
        ),
        (
            StatusCode::OK,
            Some(true),
            Some("600000000"),
            Some("Cash into 2029")
        )
    );

    assert_eq!(
        put_json(
            &app,
            &format!("/api/assets/{aid}/external-ids/sec-cik"),
            json!({ "cik": "not-digits" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (st, cik_res) = put_json(
        &app,
        &format!("/api/assets/{aid}/external-ids/sec-cik"),
        json!({ "cik": "1607678" }),
    )
    .await;
    assert_eq!(
        (st, cik_res["cik"].as_str()),
        (StatusCode::OK, Some("0001607678"))
    );

    let (st, m) = get_json(&app, "/api/research/matrix").await;
    assert_eq!(
        (
            st,
            m.as_array().unwrap().len(),
            m[0]["asset"]["ticker"].as_str(),
            m[0]["filing_count"].as_u64(),
            m[0]["runway"]["tier"].as_str(),
            m[0]["cik"].as_str()
        ),
        (
            StatusCode::OK,
            1,
            Some("VKTX"),
            Some(2),
            Some("healthy"),
            Some("0001607678")
        )
    );

    let prev_ts = after["financials"]["override_updated_at"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, note_only) = put_json(&app, &format!("/api/assets/{aid}/runway"), json!({ "override_cash": "600000000", "stated_runway_note": "Cash into 2029 (updated note)", "shelf_atm_notes": "$500M S-3ASR" })).await;
    assert_eq!(
        (st, note_only["financials"]["override_updated_at"].as_str()),
        (StatusCode::OK, Some(prev_ts.as_str()))
    );

    let (st, new_cik) = put_json(
        &app,
        &format!("/api/assets/{aid}/external-ids/sec-cik"),
        json!({ "cik": "0000320193" }),
    )
    .await;
    assert_eq!(
        (st, new_cik["cik"].as_str()),
        (StatusCode::OK, Some("0000320193"))
    );
    let (st, after_change) = get_json(&app, &format!("/api/assets/{aid}/filings")).await;
    assert_eq!(
        (st, after_change["cik"].as_str()),
        (StatusCode::OK, Some("0000320193"))
    );
    assert!(
        after_change["entity_name"].is_null()
            && after_change["synced_at"].is_null()
            && after_change["filings"].as_array().unwrap().is_empty()
    );
}

#[tokio::test]
async fn pr8_regressions_debt_override_preserves_anchor_and_shared_symbol_cache_lookup() {
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};

    let store = Store::open_in_memory().unwrap();
    let a1 = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk NYSE",
        "NYSE",
        Currency::Usd,
        AssetType::Stock,
    );
    let a2 = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk ARCA",
        "ARCA",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&a1).unwrap();
    store.upsert_asset(&a2).unwrap();

    let old_anchor = Utc::now() - Duration::days(90);
    let mut fin = BiotechFinancials::empty(a1.id(), "USD");
    fin.override_cash = Some(dec!(300_000_000));
    fin.override_quarterly_burn = Some(dec!(60_000_000));
    fin.override_updated_at = Some(old_anchor);
    store.upsert_biotech_financials(&fin).unwrap();

    let mut fin2 = BiotechFinancials::empty(a2.id(), "USD");
    fin2.cash_and_equivalents = Some(dec!(100_000_000));
    store.upsert_biotech_financials(&fin2).unwrap();

    let now = Utc::now();
    for aid in [a1.id(), a2.id()] {
        store
            .upsert_thesis(&AssetThesis {
                asset_id: aid,
                stance: ThesisStance::Bullish,
                conviction: Conviction::High,
                fair_value: Some(dec!(150)),
                body_md: "GLP-1 leader".into(),
                updated_at: now,
            })
            .unwrap();
    }
    let wl = store.get_or_create_default_watchlist().unwrap();
    store.add_watchlist_member(wl.id, a1.id()).unwrap();
    store.add_watchlist_member(wl.id, a2.id()).unwrap();
    store
        .upsert_cached_quote("NVO", &QuoteSummary::from_price("NVO", dec!(125.00), now))
        .unwrap();
    let mut f = AssetFundamentals::empty("NVO", now);
    f.market_cap = Some(500_000_000_000);
    store.upsert_cached_fundamentals("NVO", &f).unwrap();

    let app = router(AppState::new(
        store,
        sample_provider(),
        Duration::minutes(15),
    ));
    let (st, put_b) = put_json(&app, &format!("/api/assets/{}/runway", a1.id()), json!({ "override_cash": "300000000", "override_debt": "50000000", "override_quarterly_burn": "60000000" })).await;
    assert_eq!(
        (
            st,
            put_b["summary"]["total_debt"].as_str(),
            put_b["summary"]["debt_is_override"].as_bool()
        ),
        (StatusCode::OK, Some("50000000"), Some(true))
    );
    let ts =
        DateTime::parse_from_rfc3339(put_b["financials"]["override_updated_at"].as_str().unwrap())
            .unwrap()
            .with_timezone(&Utc);
    assert_eq!(ts.date_naive(), old_anchor.date_naive());

    for path in ["/api/research/matrix", "/api/research/overview"] {
        let (st, rows) = get_json(&app, path).await;
        assert_eq!((st, rows.as_array().unwrap().len()), (StatusCode::OK, 2));
        for r in rows.as_array().unwrap() {
            assert_eq!(
                (
                    r["quote"]["price"].as_str(),
                    r["fundamentals"]["market_cap"].as_u64()
                ),
                (Some("125.00"), Some(500_000_000_000))
            );
        }
    }
}

#[tokio::test]
async fn sec_8k_ex99_cache_and_readout_extraction_end_to_end() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();
    let now = Utc::now();

    let trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: aid,
        program_id: None,
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 2b Trial".into(),
        phase: "PHASE2".into(),
        overall_status: "ACTIVE_NOT_RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(176),
        primary_completion_date: None,
        primary_completion_precision: None,
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "manual".into(),
        external_id: None,
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&trial).unwrap();

    let acc = "0001607678-26-000042";
    let filing = SecFiling {
        asset_id: aid,
        accession_number: acc.into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: now.date_naive(),
        report_date: Some(now.date_naive()),
        primary_document: Some("vktx-8k.htm".into()),
        description: Some("Current Report — Clinical Topline".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000042/vktx-8k.htm"
            .into(),
        source: "sec_edgar".into(),
        items: vec!["7.01".into(), "8.01".into()],
    };
    let ex99 = SecFilingDocument {
        asset_id: aid,
        accession_number: acc.into(),
        doc_role: "ex99_1".into(),
        doc_type: "EX-99.1".into(),
        filename: "ex99-1.htm".into(),
        description: Some("Topline Readout Press Release".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000042/ex99-1.htm".into(),
        plain_text: "Viking Therapeutics Announces Positive Phase 2b Results from NCT06068946\nThe trial met its primary endpoint in the ITT population with p < 0.0001 and hazard ratio of 0.58 (95% CI: 0.41-0.82).\nCash and marketable securities expected to fund operations into 2028.".into(),
        char_count: 256,
        excerpt: "Viking Therapeutics Announces Positive Phase 2b Results from NCT06068946".into(),
        fetched_at: now,
    };
    let mock = Arc::new(
        MockResearchProvider::new()
            .with_filings(
                aid,
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics".into()),
                    filings: vec![filing],
                },
            )
            .with_filing_documents(aid, vec![ex99]),
    );
    let services = ResearchServices {
        filings: mock as Arc<dyn FilingsProvider>,
        ..ResearchServices::default()
    };
    let app = router(
        AppState::new(store, sample_provider(), Duration::minutes(15))
            .with_research_services(services),
    );

    let (st, sync_res) =
        post_json(&app, &format!("/api/assets/{aid}/filings/sync"), json!({})).await;
    assert_eq!(
        (
            st,
            sync_res["docs_cached"].as_u64(),
            sync_res["document_metas"].as_array().unwrap().len(),
            sync_res["document_metas"][0]["doc_role"].as_str()
        ),
        (StatusCode::OK, Some(1), 1, Some("ex99_1"))
    );

    let (st, doc_res) = get_json(&app, &format!("/api/assets/{aid}/filings/{acc}/documents")).await;
    assert_eq!(
        (
            st,
            doc_res["documents"].as_array().unwrap().len(),
            doc_res["documents"][0]["signals"]["nct_ids"][0].as_str(),
            doc_res["documents"][0]["readout_draft"]["suggested_nct_id"].as_str(),
            doc_res["documents"][0]["readout_draft"]["p_value"].as_str()
        ),
        (
            StatusCode::OK,
            1,
            Some("NCT06068946"),
            Some("NCT06068946"),
            Some("0.0001")
        )
    );

    let (st, refetch) = post_empty(
        &app,
        &format!("/api/assets/{aid}/filings/{acc}/fetch-documents"),
    )
    .await;
    assert_eq!(
        (st, refetch["documents"].as_array().unwrap().len()),
        (StatusCode::OK, 1)
    );

    let (st, extracted) = post_json(
        &app,
        &format!("/api/assets/{aid}/filings/{acc}/extract-readout"),
        json!({ "doc_role": "ex99_1", "trial_id": trial.id, "create_endpoint": true }),
    )
    .await;
    assert_eq!(
        (
            st,
            extracted["readout"]["trial_id"].as_str(),
            extracted["readout"]["p_value"].as_str(),
            extracted["endpoint"]["nct_id"].as_str()
        ),
        (
            StatusCode::CREATED,
            Some(trial.id.to_string().as_str()),
            Some("0.0001"),
            Some("NCT06068946")
        )
    );
}
