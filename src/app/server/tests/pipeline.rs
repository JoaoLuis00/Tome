use super::{AppState, router, sample_provider, send_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::dec;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn pipeline_trials_sync_catalysts_and_matrix_enrichment_flow() {
    use chrono::NaiveDate;

    use crate::app::server::ResearchServices;
    use crate::domain::research::{ClinicalTrialSearchHit, DatePrecision};
    use crate::market_data::AssetFundamentals;
    use crate::research_data::{
        ClinicalTrialsProvider, FilingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
    };

    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    // Hold VKTX so scope=held includes it, and cache market cap ($4B) + override cash ($200M) -> EV = $3.8B.
    store
        .upsert_transaction(
            &crate::domain::transaction::Transaction::new(
                portfolio.id(),
                aid,
                NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
                crate::domain::transaction::TransactionType::Buy {
                    quantity: dec!(10),
                    price: dec!(50),
                    fee: dec!(0),
                },
                None,
            )
            .unwrap(),
        )
        .unwrap();
    let mut f = AssetFundamentals::empty("VKTX", Utc::now());
    f.market_cap = Some(4_000_000_000);
    store.upsert_cached_fundamentals("VKTX", &f).unwrap();

    let updated_hit = ClinicalTrialSearchHit {
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 2 Study of VK2735".into(),
        sponsor: "Viking Therapeutics".into(),
        phase: "Phase 2".into(),
        overall_status: "ACTIVE_NOT_RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(180),
        primary_completion_date: NaiveDate::from_ymd_opt(2026, 9, 30),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: NaiveDate::from_ymd_opt(2027, 3, 31),
        protocol: None,
    };
    let mock = Arc::new(MockResearchProvider::new().with_trial(updated_hit));
    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<
            dyn crate::research_data::InstitutionalHoldingsProvider,
        >,
        ..ResearchServices::default()
    };

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Set $200M pro-forma cash so EV = $3.8B
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/runway"),
        Some(json!({ "override_cash": "200000000" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 2. Create lead DrugProgram -> risk-adj peak = 4B * 0.45 = 1.8B; 3x = 5.4B; 5.4 / 3.8 = 1.42x
    let (status, prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/programs"),
        Some(json!({
            "name": "VK2735",
            "modality": "peptide",
            "mechanism_of_action": "GLP-1/GIP dual agonist",
            "indication": "Obesity",
            "stage": "phase2",
            "is_lead": true,
            "peak_sales_usd": "4000000000",
            "probability_of_success": "45",
            "ownership_pct": "100",
            "peak_sales_multiple": "3.0"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let pid = prog["id"].as_str().unwrap().to_string();

    let (status, progs_res) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/programs"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(progs_res["valuation"]["lead_stage"], "phase2");
    assert_eq!(
        progs_res["valuation"]["enterprise_value_usd"],
        "3800000000.00"
    );
    assert_eq!(
        progs_res["valuation"]["total_pipeline_value_usd"],
        "5400000000.00"
    );
    assert_eq!(progs_res["valuation"]["pipeline_to_ev_ratio"], "1.42");

    // 3. Search ClinicalTrials.gov via mock provider
    let (status, hits) = send_json(
        &app,
        Method::GET,
        "/api/clinicaltrials/search?sponsor=Viking",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(hits[0]["nct_id"], "NCT06068946");

    // 4. Track trial with older status/date so sync produces a real diff!
    let (status, trial) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({
            "nct_id": "nct06068946",
            "program_id": pid,
            "brief_title": "VENTURE Phase 2",
            "phase": "Phase 2",
            "overall_status": "RECRUITING",
            "primary_completion_date": "2026-06-30",
            "primary_completion_precision": "month"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let tid = trial["id"].as_str().unwrap().to_string();

    // Duplicate NCT returns 409 Conflict
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({ "nct_id": "NCT06068946" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 5. Sync tracked trials -> detects status & primary completion shift!
    let (status, synced) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(synced["synced"], 1);
    assert_eq!(synced["changed"], 1);
    assert_eq!(synced["diffs"][0]["status_changed"], true);
    assert_eq!(synced["diffs"][0]["primary_completion_changed"], true);
    assert_eq!(synced["trials"][0]["prev_status"], "RECRUITING");
    assert_eq!(
        synced["trials"][0]["overall_status"],
        "ACTIVE_NOT_RECRUITING"
    );
    assert_eq!(
        synced["trials"][0]["prev_primary_completion_date"],
        "2026-06-30"
    );
    assert_eq!(synced["trials"][0]["primary_completion_date"], "2026-09-30");

    // 6. Create fuzzy Q3 2026 catalyst linked to program & trial
    let (status, cat) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/catalysts"),
        Some(json!({
            "title": "VENTURE Phase 2 Topline Readout",
            "catalyst_type": "phase2_readout",
            "date_precision": "quarter",
            "date_label": "Q3 2026",
            "impact": "binary",
            "program_id": pid,
            "trial_id": tid
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(cat["target_date"], "2026-09-30");
    assert_eq!(cat["date_label"], "Q3 2026");
    let cid = cat["id"].as_str().unwrap().to_string();

    // Cross-portfolio catalyst endpoint returns VKTX under scope=held with program & trial links
    let (status, cross) = send_json(
        &app,
        Method::GET,
        "/api/catalysts?scope=held&impact=binary",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cross.as_array().unwrap().len(), 1);
    assert_eq!(cross[0]["asset"]["ticker"], "VKTX");
    assert_eq!(cross[0]["program_name"], "VK2735");
    assert_eq!(cross[0]["trial_nct_id"], "NCT06068946");

    // Biotech Matrix exposes lead_stage, pipeline_to_ev_ratio, and next_catalyst!
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(matrix[0]["lead_stage"], "phase2");
    assert_eq!(matrix[0]["program_count"], 1);
    assert_eq!(matrix[0]["trial_count"], 1);
    assert_eq!(matrix[0]["pipeline_to_ev_ratio"], "1.42");
    assert_eq!(matrix[0]["next_catalyst"]["date_label"], "Q3 2026");

    // Update catalyst outcome -> Hit
    let (status, updated_cat) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/catalysts/{cid}"),
        Some(json!({ "outcome": "hit", "outcome_notes": "14.7% mean weight loss" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated_cat["outcome"], "hit");
    assert_eq!(updated_cat["outcome_notes"], "14.7% mean weight loss");

    // Delete catalyst -> 204
    let (status, _) = send_json(&app, Method::DELETE, &format!("/api/catalysts/{cid}"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn pipeline_patch_clears_nullable_fields_and_validates_inputs() {
    use crate::app::server::ResearchServices;
    use crate::research_data::{
        ClinicalTrialsProvider, FilingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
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

    let mock = Arc::new(MockResearchProvider::new());
    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<
            dyn crate::research_data::InstitutionalHoldingsProvider,
        >,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // Create program with optional fields populated, then PATCH them explicitly to null
    let (status, prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/programs"),
        Some(json!({
            "name": "VK2735",
            "partner_name": "BigPharma",
            "peak_sales_usd": "4000000000",
            "probability_of_success": "45",
            "ownership_pct": "80",
            "peak_sales_multiple": "3.5"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let pid = prog["id"].as_str().unwrap().to_string();

    let (status, cleared_prog) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/programs/{pid}"),
        Some(json!({
            "partner_name": null,
            "peak_sales_usd": null,
            "probability_of_success": null,
            "ownership_pct": null,
            "peak_sales_multiple": null
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(cleared_prog["partner_name"].is_null());
    assert!(cleared_prog["peak_sales_usd"].is_null());
    assert!(cleared_prog["probability_of_success"].is_null());
    assert!(cleared_prog["ownership_pct"].is_null());
    assert!(cleared_prog["peak_sales_multiple"].is_null());

    // Negative enrollment rejected (400); nonexistent NCT auto-fetch returns 404
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({
            "nct_id": "NCT06068946",
            "brief_title": "Bad enrollment",
            "enrollment": -10
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({ "nct_id": "NCT99999999" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Track trial linked to program, then unlink via PATCH { "program_id": null }
    let (status, trial) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/trials"),
        Some(json!({
            "nct_id": "NCT06068946",
            "program_id": pid,
            "brief_title": "VENTURE Phase 2",
            "overall_status": "RECRUITING"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let tid = trial["id"].as_str().unwrap().to_string();
    assert_eq!(trial["program_id"], pid);

    let (status, unlinked_trial) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/trials/{tid}"),
        Some(json!({ "program_id": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(unlinked_trial["program_id"].is_null());

    // Create catalyst linked to program & trial, then unlink both via null & re-bucket precision
    let (status, cat) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/catalysts"),
        Some(json!({
            "title": "Topline",
            "date_precision": "exact",
            "target_date": "2026-08-15",
            "program_id": pid,
            "trial_id": tid
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cid = cat["id"].as_str().unwrap().to_string();

    let (status, updated_cat) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/catalysts/{cid}"),
        Some(json!({
            "date_precision": "quarter",
            "program_id": null,
            "trial_id": null
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated_cat["date_label"], "Q3 2026");
    assert_eq!(updated_cat["target_date"], "2026-09-30");
    assert!(updated_cat["program_id"].is_null());
    assert!(updated_cat["trial_id"].is_null());

    // Invalid date_label even when target_date is supplied -> 400
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/catalysts"),
        Some(json!({
            "title": "Bad window",
            "date_precision": "quarter",
            "date_label": "Q9 2026",
            "target_date": "2026-08-15"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Invalid scope, negative days, and overflowing days return 400 instead of silently passing/panicking
    let (status, _) = send_json(&app, Method::GET, "/api/catalysts?scope=bogus", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(&app, Method::GET, "/api/catalysts?days=-5", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(&app, Method::GET, "/api/catalysts?days=999999999", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn phase_7a_trial_rigor_revisions_alerts_landscape_and_matrix_flow() {
    use chrono::NaiveDate;

    use crate::app::server::ResearchServices;
    use crate::domain::research::{
        ClinicalTrialSearchHit, DatePrecision, TrialArmGroup, TrialOutcome, TrialProtocolDetails,
    };
    use crate::research_data::{ClinicalTrialsProvider, MockResearchProvider};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store.add_to_watchlist(vktx.id()).unwrap();
    let vktx_id = vktx.id();

    let amended_hit = ClinicalTrialSearchHit {
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 3".into(),
        sponsor: "Viking Therapeutics".into(),
        phase: "Phase 3".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into(), "Placebo".into()],
        enrollment: Some(280), // Cut from 400 (-30% -> Critical amendment)
        primary_completion_date: NaiveDate::from_ymd_opt(2027, 6, 30),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: NaiveDate::from_ymd_opt(2028, 6, 30),
        protocol: Some(TrialProtocolDetails {
            allocation: Some("RANDOMIZED".into()),
            intervention_model: Some("PARALLEL".into()),
            masking: Some("DOUBLE".into()),
            site_count: Some(30),
            countries: vec!["United States".into(), "Germany".into()],
            arm_groups: vec![
                TrialArmGroup {
                    label: "VK2735".into(),
                    arm_type: Some("EXPERIMENTAL".into()),
                    ..Default::default()
                },
                TrialArmGroup {
                    label: "Placebo".into(),
                    arm_type: Some("PLACEBO_COMPARATOR".into()),
                    ..Default::default()
                },
            ],
            primary_outcomes: vec![TrialOutcome {
                measure: "Percent Change in Body Weight".into(),
                time_frame: Some("52 weeks".into()),
                description: None,
            }],
            has_results: true,
            ..Default::default()
        }),
    };

    let rival_hit = ClinicalTrialSearchHit {
        nct_id: "NCT07000001".into(),
        brief_title: "BigPharma Phase 3 Obesity Study".into(),
        sponsor: "BigPharma".into(),
        phase: "Phase 3".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["GLP-1 Rival".into()],
        enrollment: Some(600),
        primary_completion_date: NaiveDate::from_ymd_opt(2027, 3, 31),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: None,
        protocol: Some(TrialProtocolDetails {
            sponsor_class: Some("INDUSTRY".into()),
            ..Default::default()
        }),
    };

    let graveyard_hit = ClinicalTrialSearchHit {
        nct_id: "NCT07000002".into(),
        brief_title: "Failed GLP-1 Obesity Trial".into(),
        sponsor: "OldBio".into(),
        phase: "Phase 2".into(),
        overall_status: "TERMINATED".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["GLP-1 Old".into()],
        enrollment: Some(120),
        primary_completion_date: NaiveDate::from_ymd_opt(2024, 5, 31),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: None,
        protocol: Some(TrialProtocolDetails {
            sponsor_class: Some("INDUSTRY".into()),
            why_stopped: Some("Terminated for futility at interim analysis".into()),
            ..Default::default()
        }),
    };

    let mock = Arc::new(
        MockResearchProvider::new()
            .with_trial(amended_hit)
            .with_trial(rival_hit)
            .with_trial(graveyard_hit),
    );
    let services = ResearchServices {
        clinical_trials: mock as Arc<dyn ClinicalTrialsProvider>,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state);

    // 1. Create a DrugProgram for landscape testing
    let (status, prog) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{vktx_id}/programs"),
        Some(json!({
            "name": "VK2735",
            "modality": "peptide",
            "mechanism_of_action": "GLP-1",
            "indication": "Obesity",
            "stage": "phase3",
            "is_lead": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let prog_id = prog["id"].as_str().unwrap().to_string();

    // 2. Track trial with initial protocol (N=400, Overall Survival primary outcome, has_results=false)
    let (status, tracked) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{vktx_id}/trials"),
        Some(json!({
            "nct_id": "NCT06068946",
            "program_id": prog_id,
            "brief_title": "VENTURE Phase 3",
            "phase": "Phase 3",
            "overall_status": "RECRUITING",
            "conditions": ["Obesity"],
            "interventions": ["VK2735", "Placebo"],
            "enrollment": 400,
            "primary_completion_date": "2027-06-30",
            "protocol": {
                "allocation": "RANDOMIZED",
                "intervention_model": "PARALLEL",
                "masking": "DOUBLE",
                "site_count": 30,
                "countries": ["United States", "Germany"],
                "arm_groups": [
                    { "label": "VK2735", "arm_type": "EXPERIMENTAL" },
                    { "label": "Placebo", "arm_type": "PLACEBO_COMPARATOR" }
                ],
                "primary_outcomes": [
                    { "measure": "Overall Survival", "time_frame": "52 weeks" }
                ],
                "has_results": false
            }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let trial_id = tracked["id"].as_str().unwrap().to_string();
    assert_eq!(tracked["rigor"]["grade"], "A");
    assert_eq!(tracked["rigor"]["total"], "100");
    assert_eq!(tracked["revision_count"], 0);

    // 3. Sync trials -> detects -30% enrollment cut, primary endpoint swap, and has_results posted
    let (status, sync_resp) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{vktx_id}/trials/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync_resp["changed"], 1);
    let amendments = sync_resp["diffs"][0]["amendments"].as_array().unwrap();
    assert_eq!(amendments.len(), 3);
    assert_eq!(sync_resp["trials"][0]["revision_count"], 1);

    // 4. Revision history endpoint returns persisted amendments
    let (status, revs) = send_json(
        &app,
        Method::GET,
        &format!("/api/trials/{trial_id}/revisions"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revs.as_array().unwrap().len(), 1);
    assert_eq!(revs[0]["amendments"].as_array().unwrap().len(), 3);

    // 5. Critical TrialShift alert emitted for protocol amendments on watchlisted asset
    let (status, alerts_resp) = send_json(&app, Method::GET, "/api/alerts", None).await;
    assert_eq!(status, StatusCode::OK);
    let alerts = alerts_resp["alerts"].as_array().unwrap();
    assert!(
        alerts
            .iter()
            .any(|a| a["kind"] == "trial_shift" && a["severity"] == "critical"),
        "expected critical trial_shift alert for enrollment cut + endpoint swap"
    );

    // 6. PATCH endpoint_hardness_override recalculates rigor score
    let (status, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/trials/{trial_id}"),
        Some(json!({ "endpoint_hardness_override": "hard_clinical" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["rigor"]["endpoint_hardness"], "hard_clinical");
    assert_eq!(patched["rigor"]["endpoint_hardness_is_override"], true);

    // 7. Biotech Matrix surfaces lead_trial_rigor_grade & score
    let (status, matrix) = send_json(&app, Method::GET, "/api/research/matrix", None).await;
    assert_eq!(status, StatusCode::OK);
    let row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["id"] == vktx_id.to_string())
        .expect("VKTX matrix row");
    assert_eq!(row["lead_trial_rigor_grade"], "A");
    assert!(row["lead_trial_rigor_score"].is_string());

    // 8. Program Landscape & Graveyard endpoint buckets rivals vs. terminated studies
    let (status, landscape) = send_json(
        &app,
        Method::GET,
        &format!("/api/programs/{prog_id}/landscape"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(landscape["summary"]["active_count"], 1);
    assert_eq!(landscape["summary"]["graveyard_count"], 1);
    assert_eq!(landscape["graveyard"][0]["nct_id"], "NCT07000002");
    assert_eq!(
        landscape["summary"]["stop_reasons"][0]["category"],
        "efficacy_futility"
    );

    // 9. Explicit empty ?condition= clears program.indication default; invalid filters return 400
    let (status, cleared) = send_json(
        &app,
        Method::GET,
        &format!("/api/programs/{prog_id}/landscape?condition=&terms=GLP-1&phases=Phase%203"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cleared["query"]["condition"], "");
    assert_eq!(cleared["query"]["terms"], "GLP-1");
    assert_eq!(cleared["query"]["phases"], json!(["PHASE3"]));

    let (status, _) = send_json(
        &app,
        Method::GET,
        &format!("/api/programs/{prog_id}/landscape?statuses=NOT_A_REAL_STATUS"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send_json(
        &app,
        Method::GET,
        "/api/clinicaltrials/landscape?condition=Obesity&phases=Phase99",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
