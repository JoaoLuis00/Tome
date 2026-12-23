use super::{AppState, router, sample_provider, send_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::market_data::AssetFundamentals;
use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::dec;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn research_thesis_notes_analyst_ratings_overview_and_settings_work() {
    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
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

    // Thesis starts empty, validates fair_value, then saves
    let (status, empty) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/thesis"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(empty["thesis"].is_null());

    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/thesis"),
        Some(json!({
            "stance": "bullish",
            "conviction": "high",
            "fair_value": "-5",
            "body_md": "bad"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, saved) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/thesis"),
        Some(json!({
            "stance": "bullish",
            "conviction": "high",
            "fair_value": "110.00",
            "body_md": "## Bull Case\nBest-in-class oral GLP-1."
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["stance"], "bullish");
    assert_eq!(saved["fair_value"], "110.00");

    // Research notes CRUD + category filtering
    let (status, note) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/notes"),
        Some(json!({
            "note_date": "2026-03-10",
            "category": "trial_data",
            "title": "Oral Phase 2 topline",
            "body_md": "Clean tolerability profile."
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let note_id = note["id"].as_str().unwrap().to_string();

    let (status, updated) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/notes/{note_id}"),
        Some(json!({ "title": "Oral Phase 2 topline (updated)" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["title"], "Oral Phase 2 topline (updated)");

    let (status, filtered) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/notes?category=filing"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(filtered.as_array().unwrap().len(), 0);

    // Per-bank analyst ratings CRUD
    let (status, rating) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/analyst-ratings"),
        Some(json!({
            "firm": "Goldman Sachs",
            "rating": "Buy",
            "action": "initiated",
            "price_target": "115",
            "rating_date": "2026-03-12",
            "notes": "Obesity pipeline catalyst"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let rating_id = rating["id"].as_str().unwrap().to_string();
    assert_eq!(rating["source"], "manual");

    // Research overview bulk rollup
    let (status, overview) = send_json(&app, Method::GET, "/api/research/overview", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overview.as_array().unwrap().len(), 1);
    assert_eq!(overview[0]["asset"]["ticker"], "VKTX");
    assert_eq!(overview[0]["note_count"], 1);
    assert_eq!(overview[0]["analyst_rating_count"], 1);
    assert_eq!(overview[0]["fundamentals"]["target_mean"], "98.50");

    // Clean delete of note & rating
    let (status, _) = send_json(&app, Method::DELETE, &format!("/api/notes/{note_id}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/analyst-ratings/{rating_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Settings validation + secret masking preservation
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "sec_user_agent": "no-email-here" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, settings) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "sec_user_agent": "TomeResearch analyst@example.com",
            "openfigi_api_key": "secret-token-9876"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        settings["sec_user_agent"]["value"],
        "TomeResearch analyst@example.com"
    );
    assert_eq!(settings["openfigi_api_key"]["value"], "****9876");
    assert_eq!(settings["openfigi_api_key"]["is_set"], true);

    // Sending masked placeholder back keeps the existing key intact
    let (status, settings2) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "openfigi_api_key": "****9876" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings2["openfigi_api_key"]["value"], "****9876");
}

#[tokio::test]
async fn sec_filings_runway_overrides_and_biotech_matrix_end_to_end() {
    use std::sync::Arc;

    use chrono::NaiveDate;

    use crate::app::server::ResearchServices;
    use crate::domain::research::{FilingCategory, SecFiling};
    use crate::research_data::{
        FilingsSyncResult, MockResearchProvider, NoopAnalystRatingsProvider, XbrlFinancialsSnapshot,
    };

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    let mock_sec = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_filings(
                aid,
                FilingsSyncResult {
                    cik: "0001607678".into(),
                    entity_name: Some("Viking Therapeutics, Inc.".into()),
                    filings: vec![
                        SecFiling {
                            asset_id: aid,
                            accession_number: "0001607678-26-000015".into(),
                            form_type: "S-3ASR".into(),
                            category: FilingCategory::Dilution,
                            filing_date: NaiveDate::from_ymd_opt(2026, 5, 2).unwrap(),
                            report_date: None,
                            primary_document: Some("s3asr.htm".into()),
                            description: Some("Automatic shelf".into()),
                            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000015/s3asr.htm".into(),
                            source: "mock_sec".into(),
                            items: Vec::new(),
                        },
                        SecFiling {
                            asset_id: aid,
                            accession_number: "0001607678-26-000010".into(),
                            form_type: "10-Q".into(),
                            category: FilingCategory::Financial,
                            filing_date: NaiveDate::from_ymd_opt(2026, 4, 28).unwrap(),
                            report_date: NaiveDate::from_ymd_opt(2026, 3, 31),
                            primary_document: Some("q1.htm".into()),
                            description: Some("Form 10-Q".into()),
                            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000010/q1.htm".into(),
                            source: "mock_sec".into(),
                            items: Vec::new(),
                        },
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
                    quarterly_operating_burn: Some(dec!(60_000_000)), // 15.0m (Watch)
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
        filings: Arc::clone(&mock_sec) as Arc<dyn crate::research_data::FilingsProvider>,
        xbrl: Arc::clone(&mock_sec) as Arc<dyn crate::research_data::XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock_sec)
            as Arc<dyn crate::research_data::ClinicalTrialsProvider>,
        institutional_holdings: mock_sec
            as Arc<dyn crate::research_data::InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Syncing without SEC User-Agent returns 422 with clear guidance
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // 2. Configure SEC User-Agent in Settings
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "sec_user_agent": "TomeResearch test@example.com" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 3. Sync filings -> 2 new; re-sync -> 0 new
    let (status, synced) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(synced["cik"], "0001607678");
    assert_eq!(synced["total_filings"], 2);
    assert_eq!(synced["new_filings"], 2);

    let (status, resynced) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resynced["new_filings"], 0);

    // 4. Filter cached filings by category
    let (status, dilution) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/filings?category=dilution"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(dilution["filings"].as_array().unwrap().len(), 1);
    assert_eq!(dilution["filings"][0]["form_type"], "S-3ASR");

    // 5. Sync XBRL runway
    let (status, runway) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/runway/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(runway["summary"]["total_cash"], "300000000");
    assert_eq!(runway["summary"]["net_cash"], "250000000");
    assert_eq!(runway["summary"]["runway_months"], "15.0");
    assert_eq!(runway["summary"]["reported_runway_months"], "15.0");
    assert_eq!(runway["summary"]["tier"], "watch");
    assert_eq!(runway["summary"]["dilution_1y_pct"], "10.00");

    // 6. Save pro-forma overrides (e.g. post-quarter raise -> 600M cash -> 30.0m Healthy)
    let (status, overridden) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/runway"),
        Some(json!({
            "override_cash": "600000000",
            "stated_runway_note": "Cash into 2029",
            "shelf_atm_notes": "$500M S-3ASR"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overridden["summary"]["cash_is_override"], true);
    assert_eq!(overridden["summary"]["runway_months"], "30.0");
    assert_eq!(overridden["summary"]["tier"], "healthy");

    // Re-syncing XBRL preserves manual overrides!
    let (status, after_resync) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/runway/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after_resync["summary"]["cash_is_override"], true);
    assert_eq!(after_resync["summary"]["total_cash"], "600000000");
    assert_eq!(
        after_resync["financials"]["stated_runway_note"],
        "Cash into 2029"
    );

    // 7. Manual SEC CIK override validation & save
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/external-ids/sec-cik"),
        Some(json!({ "cik": "not-digits" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, cik_res) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/external-ids/sec-cik"),
        Some(json!({ "cik": "1607678" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cik_res["cik"], "0001607678");

    // 8. Cross-portfolio Biotech Matrix returns VKTX with runway & filing count
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(matrix.as_array().unwrap().len(), 1);
    assert_eq!(matrix[0]["asset"]["ticker"], "VKTX");
    assert_eq!(matrix[0]["filing_count"], 2);
    assert_eq!(matrix[0]["runway"]["tier"], "healthy");
    assert_eq!(matrix[0]["cik"], "0001607678");

    // 9. Text-only override note edit preserves override_updated_at anchor
    let prev_override_ts = after_resync["financials"]["override_updated_at"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, note_only) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/runway"),
        Some(json!({
            "override_cash": "600000000",
            "stated_runway_note": "Cash into 2029 (updated note)",
            "shelf_atm_notes": "$500M S-3ASR"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        note_only["financials"]["override_updated_at"].as_str(),
        Some(prev_override_ts.as_str())
    );

    // 10. Changing CIK to a different issuer clears stale entity_name, synced_at, and filings
    let (status, new_cik) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/external-ids/sec-cik"),
        Some(json!({ "cik": "0000320193" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(new_cik["cik"], "0000320193");

    let (status, after_cik_change) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/filings"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after_cik_change["cik"], "0000320193");
    assert!(after_cik_change["entity_name"].is_null());
    assert!(after_cik_change["synced_at"].is_null());
    assert!(after_cik_change["filings"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn pr8_regressions_debt_override_preserves_anchor_and_shared_symbol_cache_lookup() {
    use crate::domain::research::{AssetThesis, BiotechFinancials, Conviction, ThesisStance};
    use crate::market_data::{AssetFundamentals, QuoteSummary};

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

    // Seed a historical pro-forma cash override anchored 90 days ago on a1.
    let old_anchor = Utc::now() - Duration::days(90);
    let mut fin = BiotechFinancials::empty(a1.id(), "USD");
    fin.override_cash = Some(dec!(300_000_000));
    fin.override_quarterly_burn = Some(dec!(60_000_000));
    fin.override_updated_at = Some(old_anchor);
    store.upsert_biotech_financials(&fin).unwrap();

    // Seed financials and theses on both assets so they appear in Biotech Matrix and Research Overview.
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
    store
        .upsert_cached_fundamentals(
            "NVO",
            &AssetFundamentals {
                symbol: "NVO".into(),
                as_of: now,
                market_cap: Some(500_000_000_000),
                ..AssetFundamentals::empty("NVO", now)
            },
        )
        .unwrap();

    let state = AppState::new(store, sample_provider(), Duration::minutes(15));
    let app = router(state.clone());

    // 1. Updating override_debt alone must NOT reset override_updated_at (cash_out_date anchor).
    let (status, put_body) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{}/runway", a1.id()),
        Some(json!({
            "override_cash": "300000000",
            "override_debt": "50000000",
            "override_quarterly_burn": "60000000"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(put_body["summary"]["total_debt"], "50000000");
    assert_eq!(put_body["summary"]["debt_is_override"], true);
    let updated_at_str = put_body["financials"]["override_updated_at"]
        .as_str()
        .unwrap();
    let updated_at = chrono::DateTime::parse_from_rfc3339(updated_at_str)
        .unwrap()
        .with_timezone(&Utc);
    assert_eq!(
        updated_at.date_naive(),
        old_anchor.date_naive(),
        "editing override_debt alone must not shift override_updated_at"
    );

    // 2. Both assets sharing market_symbol "NVO" receive cached quote and fundamentals
    //    in both /api/research/matrix and /api/research/overview.
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    let m_rows = matrix.as_array().unwrap();
    assert_eq!(m_rows.len(), 2);
    for row in m_rows {
        assert_eq!(row["quote"]["price"], "125.00");
        assert_eq!(row["fundamentals"]["market_cap"], 500_000_000_000_u64);
    }

    let (status, overview) = send_json(&app, Method::GET, "/api/research/overview", None).await;
    assert_eq!(status, StatusCode::OK);
    let o_rows = overview.as_array().unwrap();
    assert_eq!(o_rows.len(), 2);
    for row in o_rows {
        assert_eq!(row["quote"]["price"], "125.00");
        assert_eq!(row["fundamentals"]["market_cap"], 500_000_000_000_u64);
    }
}

#[tokio::test]
async fn sec_8k_ex99_cache_and_readout_extraction_end_to_end() {
    use crate::app::server::ResearchServices;
    use crate::domain::research::{ClinicalTrial, FilingCategory, SecFiling, SecFilingDocument};
    use crate::ids::ClinicalTrialId;
    use crate::research_data::{FilingsProvider, FilingsSyncResult, MockResearchProvider};

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();

    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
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
            .to_string(),
        source: "sec_edgar".into(),
        items: vec!["7.01".into(), "8.01".into()],
    };
    let ex99_doc = SecFilingDocument {
        asset_id: aid,
        accession_number: acc.into(),
        doc_role: "ex99_1".into(),
        doc_type: "EX-99.1".into(),
        filename: "ex99-1.htm".into(),
        description: Some("Topline Readout Press Release".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000042/ex99-1.htm"
            .to_string(),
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
            .with_filing_documents(aid, vec![ex99_doc]),
    );
    let services = ResearchServices {
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Sync filings also caches material 8-K/Ex.99 document metas
    let (status, sync_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync_res["docs_cached"], 1);
    assert_eq!(sync_res["document_metas"].as_array().unwrap().len(), 1);
    assert_eq!(sync_res["document_metas"][0]["doc_role"], "ex99_1");

    // 2. GET documents returns full text + extracted signals + pre-filled readout draft
    let (status, doc_res) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/filings/{acc}/documents"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(doc_res["documents"].as_array().unwrap().len(), 1);
    assert_eq!(
        doc_res["documents"][0]["signals"]["nct_ids"][0],
        "NCT06068946"
    );
    assert_eq!(
        doc_res["documents"][0]["readout_draft"]["suggested_nct_id"],
        "NCT06068946"
    );
    assert_eq!(
        doc_res["documents"][0]["readout_draft"]["p_value"],
        "0.0001"
    );

    // 3. POST fetch-documents re-fetches / returns cached documents cleanly
    let (status, refetch_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/{acc}/fetch-documents"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refetch_res["documents"].as_array().unwrap().len(), 1);

    // 4. POST extract-readout persists both TrialReadout and linked ReadoutEndpoint
    let (status, extracted) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/{acc}/extract-readout"),
        Some(json!({
            "doc_role": "ex99_1",
            "trial_id": trial.id,
            "create_endpoint": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(extracted["readout"]["trial_id"], trial.id.to_string());
    assert_eq!(extracted["readout"]["p_value"], "0.0001");
    assert_eq!(extracted["endpoint"]["nct_id"], "NCT06068946");
}
