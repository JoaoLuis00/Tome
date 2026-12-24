use super::{
    AppState, ResearchServices, delete_json, get_json, patch_json, post_empty, post_json, put_json,
    router, sample_provider, stock,
};
use crate::app::storage::Store;
use crate::domain::research::{
    ClinicalTrialSearchHit, DatePrecision, TrialArmGroup, TrialOutcome, TrialProtocolDetails,
};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::AssetFundamentals;
use crate::research_data::{
    ClinicalTrialsProvider, FilingsProvider, InstitutionalHoldingsProvider, MockResearchProvider,
    NoopAnalystRatingsProvider, XbrlFinancialsProvider,
};
use axum::http::StatusCode;
use chrono::{Duration, NaiveDate, Utc};
use rust_decimal::dec;
use serde_json::json;
use std::sync::Arc;

fn research_services_from(mock: Arc<MockResearchProvider>) -> ResearchServices {
    ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    }
}

#[tokio::test]
async fn pipeline_trials_sync_catalysts_and_matrix_enrichment_flow() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    store
        .upsert_transaction(
            &Transaction::new(
                portfolio.id(),
                aid,
                NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
                TransactionType::buy(dec!(10), dec!(50)).unwrap(),
                None,
            )
            .unwrap(),
        )
        .unwrap();
    let mut f = AssetFundamentals::empty("VKTX", Utc::now());
    f.market_cap = Some(4_000_000_000);
    store.upsert_cached_fundamentals("VKTX", &f).unwrap();

    let hit = ClinicalTrialSearchHit {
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
    let mock = Arc::new(MockResearchProvider::new().with_trial(hit));
    let app = router(
        AppState::new(store, sample_provider(), Duration::minutes(15))
            .with_research_services(research_services_from(mock)),
    );

    assert_eq!(
        put_json(
            &app,
            &format!("/api/assets/{aid}/runway"),
            json!({ "override_cash": "200000000" })
        )
        .await
        .0,
        StatusCode::OK
    );

    let (st, prog) = post_json(&app, &format!("/api/assets/{aid}/programs"), json!({ "name": "VK2735", "modality": "peptide", "mechanism_of_action": "GLP-1/GIP dual agonist", "indication": "Obesity", "stage": "phase2", "is_lead": true, "peak_sales_usd": "4000000000", "probability_of_success": "45", "ownership_pct": "100", "peak_sales_multiple": "3.0" })).await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = prog["id"].as_str().unwrap().to_string();

    let (st, progs_res) = get_json(&app, &format!("/api/assets/{aid}/programs")).await;
    let pv = &progs_res["valuation"];
    assert_eq!(
        (
            st,
            pv["lead_stage"].as_str(),
            pv["enterprise_value_usd"].as_str(),
            pv["total_pipeline_value_usd"].as_str(),
            pv["pipeline_to_ev_ratio"].as_str()
        ),
        (
            StatusCode::OK,
            Some("phase2"),
            Some("3800000000.00"),
            Some("5400000000.00"),
            Some("1.42")
        )
    );

    let (st, hits) = get_json(&app, "/api/clinicaltrials/search?sponsor=Viking").await;
    assert_eq!(
        (
            st,
            hits.as_array().unwrap().len(),
            hits[0]["nct_id"].as_str()
        ),
        (StatusCode::OK, 1, Some("NCT06068946"))
    );

    let (st, trial) = post_json(&app, &format!("/api/assets/{aid}/trials"), json!({ "nct_id": "nct06068946", "program_id": pid, "brief_title": "VENTURE Phase 2", "phase": "Phase 2", "overall_status": "RECRUITING", "primary_completion_date": "2026-06-30", "primary_completion_precision": "month" })).await;
    assert_eq!(st, StatusCode::CREATED);
    let tid = trial["id"].as_str().unwrap().to_string();
    assert_eq!(
        post_json(
            &app,
            &format!("/api/assets/{aid}/trials"),
            json!({ "nct_id": "NCT06068946" })
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    let (st, synced) = post_empty(&app, &format!("/api/assets/{aid}/trials/sync")).await;
    assert_eq!(
        (
            st,
            synced["synced"].as_u64(),
            synced["changed"].as_u64(),
            synced["diffs"][0]["status_changed"].as_bool(),
            synced["diffs"][0]["primary_completion_changed"].as_bool()
        ),
        (StatusCode::OK, Some(1), Some(1), Some(true), Some(true))
    );
    assert_eq!(
        (
            synced["trials"][0]["prev_status"].as_str(),
            synced["trials"][0]["overall_status"].as_str(),
            synced["trials"][0]["prev_primary_completion_date"].as_str(),
            synced["trials"][0]["primary_completion_date"].as_str()
        ),
        (
            Some("RECRUITING"),
            Some("ACTIVE_NOT_RECRUITING"),
            Some("2026-06-30"),
            Some("2026-09-30")
        )
    );

    let (st, cat) = post_json(&app, &format!("/api/assets/{aid}/catalysts"), json!({ "title": "VENTURE Phase 2 Topline Readout", "catalyst_type": "phase2_readout", "date_precision": "quarter", "date_label": "Q3 2026", "impact": "binary", "program_id": pid, "trial_id": tid })).await;
    assert_eq!(
        (st, cat["target_date"].as_str(), cat["date_label"].as_str()),
        (StatusCode::CREATED, Some("2026-09-30"), Some("Q3 2026"))
    );
    let cid = cat["id"].as_str().unwrap();

    let (st, cross) = get_json(&app, "/api/catalysts?scope=held&impact=binary").await;
    assert_eq!(
        (
            st,
            cross.as_array().unwrap().len(),
            cross[0]["asset"]["ticker"].as_str(),
            cross[0]["program_name"].as_str(),
            cross[0]["trial_nct_id"].as_str()
        ),
        (
            StatusCode::OK,
            1,
            Some("VKTX"),
            Some("VK2735"),
            Some("NCT06068946")
        )
    );

    let (st, mx) = get_json(&app, "/api/research/matrix").await;
    assert_eq!(
        (
            st,
            mx[0]["lead_stage"].as_str(),
            mx[0]["program_count"].as_u64(),
            mx[0]["trial_count"].as_u64(),
            mx[0]["pipeline_to_ev_ratio"].as_str(),
            mx[0]["next_catalyst"]["date_label"].as_str()
        ),
        (
            StatusCode::OK,
            Some("phase2"),
            Some(1),
            Some(1),
            Some("1.42"),
            Some("Q3 2026")
        )
    );

    let (st, up) = patch_json(
        &app,
        &format!("/api/catalysts/{cid}"),
        json!({ "outcome": "hit", "outcome_notes": "14.7% mean weight loss" }),
    )
    .await;
    assert_eq!(
        (st, up["outcome"].as_str(), up["outcome_notes"].as_str()),
        (StatusCode::OK, Some("hit"), Some("14.7% mean weight loss"))
    );
    assert_eq!(
        delete_json(&app, &format!("/api/catalysts/{cid}")).await.0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn pipeline_patch_clears_nullable_fields_and_validates_inputs() {
    let store = Store::open_in_memory().unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();
    let app = router(
        AppState::new(store, sample_provider(), Duration::minutes(15)).with_research_services(
            research_services_from(Arc::new(MockResearchProvider::new())),
        ),
    );

    let (st, prog) = post_json(&app, &format!("/api/assets/{aid}/programs"), json!({ "name": "VK2735", "partner_name": "BigPharma", "peak_sales_usd": "4000000000", "probability_of_success": "45", "ownership_pct": "80", "peak_sales_multiple": "3.5" })).await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = prog["id"].as_str().unwrap().to_string();

    let (st, cleared) = patch_json(&app, &format!("/api/programs/{pid}"), json!({ "partner_name": null, "peak_sales_usd": null, "probability_of_success": null, "ownership_pct": null, "peak_sales_multiple": null })).await;
    assert_eq!(st, StatusCode::OK);
    for k in [
        "partner_name",
        "peak_sales_usd",
        "probability_of_success",
        "ownership_pct",
        "peak_sales_multiple",
    ] {
        assert!(cleared[k].is_null());
    }

    assert_eq!(
        post_json(
            &app,
            &format!("/api/assets/{aid}/trials"),
            json!({ "nct_id": "NCT06068946", "brief_title": "Bad", "enrollment": -10 })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post_json(
            &app,
            &format!("/api/assets/{aid}/trials"),
            json!({ "nct_id": "NCT99999999" })
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let (st, trial) = post_json(&app, &format!("/api/assets/{aid}/trials"), json!({ "nct_id": "NCT06068946", "program_id": pid, "brief_title": "VENTURE Phase 2", "overall_status": "RECRUITING" })).await;
    assert_eq!(
        (st, trial["program_id"].as_str()),
        (StatusCode::CREATED, Some(pid.as_str()))
    );
    let tid = trial["id"].as_str().unwrap();
    let (st, unlinked) = patch_json(
        &app,
        &format!("/api/trials/{tid}"),
        json!({ "program_id": null }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(unlinked["program_id"].is_null());

    let (st, cat) = post_json(&app, &format!("/api/assets/{aid}/catalysts"), json!({ "title": "Topline", "date_precision": "exact", "target_date": "2026-08-15", "program_id": pid, "trial_id": tid })).await;
    assert_eq!(st, StatusCode::CREATED);
    let cid = cat["id"].as_str().unwrap();
    let (st, ucat) = patch_json(
        &app,
        &format!("/api/catalysts/{cid}"),
        json!({ "date_precision": "quarter", "program_id": null, "trial_id": null }),
    )
    .await;
    assert_eq!(
        (
            st,
            ucat["date_label"].as_str(),
            ucat["target_date"].as_str()
        ),
        (StatusCode::OK, Some("Q3 2026"), Some("2026-09-30"))
    );
    assert!(ucat["program_id"].is_null() && ucat["trial_id"].is_null());

    assert_eq!(post_json(&app, &format!("/api/assets/{aid}/catalysts"), json!({ "title": "Bad window", "date_precision": "quarter", "date_label": "Q9 2026", "target_date": "2026-08-15" })).await.0, StatusCode::BAD_REQUEST);
    for bad in [
        "/api/catalysts?scope=bogus",
        "/api/catalysts?days=-5",
        "/api/catalysts?days=999999999",
    ] {
        assert_eq!(get_json(&app, bad).await.0, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn phase_7a_trial_rigor_revisions_alerts_landscape_and_matrix_flow() {
    let store = Store::open_in_memory().unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
    store.upsert_asset(&vktx).unwrap();
    store.add_to_watchlist(vktx.id()).unwrap();
    let aid = vktx.id();

    let amended = ClinicalTrialSearchHit {
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 3".into(),
        sponsor: "Viking Therapeutics".into(),
        phase: "Phase 3".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into(), "Placebo".into()],
        enrollment: Some(280),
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
    let rival = ClinicalTrialSearchHit {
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
    let graveyard = ClinicalTrialSearchHit {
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
            .with_trial(amended)
            .with_trial(rival)
            .with_trial(graveyard),
    );
    let app = router(
        AppState::new(store, sample_provider(), Duration::minutes(15)).with_research_services(
            ResearchServices {
                clinical_trials: mock as Arc<dyn ClinicalTrialsProvider>,
                ..ResearchServices::default()
            },
        ),
    );

    let (st, prog) = post_json(&app, &format!("/api/assets/{aid}/programs"), json!({ "name": "VK2735", "modality": "peptide", "mechanism_of_action": "GLP-1", "indication": "Obesity", "stage": "phase3", "is_lead": true })).await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = prog["id"].as_str().unwrap().to_string();

    let (st, tracked) = post_json(
        &app,
        &format!("/api/assets/{aid}/trials"),
        json!({
            "nct_id": "NCT06068946", "program_id": pid, "brief_title": "VENTURE Phase 3", "phase": "Phase 3", "overall_status": "RECRUITING",
            "conditions": ["Obesity"], "interventions": ["VK2735", "Placebo"], "enrollment": 400, "primary_completion_date": "2027-06-30",
            "protocol": {
                "allocation": "RANDOMIZED", "intervention_model": "PARALLEL", "masking": "DOUBLE", "site_count": 30, "countries": ["United States", "Germany"],
                "arm_groups": [{ "label": "VK2735", "arm_type": "EXPERIMENTAL" }, { "label": "Placebo", "arm_type": "PLACEBO_COMPARATOR" }],
                "primary_outcomes": [{ "measure": "Overall Survival", "time_frame": "52 weeks" }], "has_results": false
            }
        }),
    )
    .await;
    assert_eq!(
        (
            st,
            tracked["rigor"]["grade"].as_str(),
            tracked["rigor"]["total"].as_str(),
            tracked["revision_count"].as_u64()
        ),
        (StatusCode::CREATED, Some("A"), Some("100"), Some(0))
    );
    let tid = tracked["id"].as_str().unwrap().to_string();

    let (st, sync) = post_empty(&app, &format!("/api/assets/{aid}/trials/sync")).await;
    assert_eq!(
        (
            st,
            sync["changed"].as_u64(),
            sync["diffs"][0]["amendments"].as_array().unwrap().len(),
            sync["trials"][0]["revision_count"].as_u64()
        ),
        (StatusCode::OK, Some(1), 3, Some(1))
    );

    let (st, revs) = get_json(&app, &format!("/api/trials/{tid}/revisions")).await;
    assert_eq!(
        (
            st,
            revs.as_array().unwrap().len(),
            revs[0]["amendments"].as_array().unwrap().len()
        ),
        (StatusCode::OK, 1, 3)
    );

    let (st, alerts) = get_json(&app, "/api/alerts").await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        alerts["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["kind"] == "trial_shift" && a["severity"] == "critical")
    );

    let (st, patched) = patch_json(
        &app,
        &format!("/api/trials/{tid}"),
        json!({ "endpoint_hardness_override": "hard_clinical" }),
    )
    .await;
    assert_eq!(
        (
            st,
            patched["rigor"]["endpoint_hardness"].as_str(),
            patched["rigor"]["endpoint_hardness_is_override"].as_bool()
        ),
        (StatusCode::OK, Some("hard_clinical"), Some(true))
    );

    let (st, matrix) = get_json(&app, "/api/research/matrix").await;
    assert_eq!(st, StatusCode::OK);
    let row = matrix
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["asset"]["id"] == aid.to_string())
        .unwrap();
    assert_eq!(row["lead_trial_rigor_grade"], "A");
    assert!(row["lead_trial_rigor_score"].is_string());

    let (st, ls) = get_json(&app, &format!("/api/programs/{pid}/landscape")).await;
    assert_eq!(
        (
            st,
            ls["summary"]["active_count"].as_u64(),
            ls["summary"]["graveyard_count"].as_u64(),
            ls["graveyard"][0]["nct_id"].as_str(),
            ls["summary"]["stop_reasons"][0]["category"].as_str()
        ),
        (
            StatusCode::OK,
            Some(1),
            Some(1),
            Some("NCT07000002"),
            Some("efficacy_futility")
        )
    );

    let (st, cleared) = get_json(
        &app,
        &format!("/api/programs/{pid}/landscape?condition=&terms=GLP-1&phases=Phase%203"),
    )
    .await;
    assert_eq!(
        (
            st,
            cleared["query"]["condition"].as_str(),
            cleared["query"]["terms"].as_str()
        ),
        (StatusCode::OK, Some(""), Some("GLP-1"))
    );
    assert_eq!(cleared["query"]["phases"], json!(["PHASE3"]));
    assert_eq!(
        get_json(
            &app,
            &format!("/api/programs/{pid}/landscape?statuses=NOT_A_REAL_STATUS")
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get_json(
            &app,
            "/api/clinicaltrials/landscape?condition=Obesity&phases=Phase99"
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}
