use std::sync::Arc;

use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::dec;

use crate::app::storage::Store;
use crate::domain::discovery::DiscoveryPdufaEvent;
use crate::domain::funds::{CusipTickerMapping, FundCategory, PutCall, TrackedFund};
use crate::domain::market_calendar::DiscoveryConferenceEvent;
use crate::domain::research::{ClinicalTrialSearchHit, DatePrecision, TrialProtocolDetails};
use crate::ids::TrackedFundId;
use crate::research_data::{
    ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, MockResearchProvider,
    PressReleaseProvider,
};

use super::{AppState, ResearchServices, router, sample_provider, send_json};

#[tokio::test]
async fn market_catalyst_calendar_syncs_merges_and_filters_by_stage_timeframe_and_specialists() {
    let store = Store::open_in_memory().unwrap();
    let today = Utc::now().date_naive();
    let now = Utc::now();

    // Seed a specialist biotech fund holding CYTK (unheld in portfolio)
    let fund = match store.get_tracked_fund_by_cik("0001263508").unwrap() {
        Some(existing) => existing,
        None => {
            let f = TrackedFund {
                id: TrackedFundId::new(),
                cik: "0001263508".into(),
                name: "Baker Bros. Advisors LP".into(),
                short_name: "Baker Bros".into(),
                category: FundCategory::BiotechSpecialist,
                enabled: true,
                created_at: now,
            };
            store.create_tracked_fund(&f).unwrap();
            f
        }
    };
    use std::collections::HashMap;
    let cusip_mapping = CusipTickerMapping {
        cusip: "23282W605".into(),
        ticker: Some("CYTK".into()),
        exchange: Some("NASDAQ".into()),
        name: Some("CYTOKINETICS INC".into()),
        figi: None,
        source: "test".into(),
        updated_at: now,
    };
    store
        .upsert_cusip_mappings(std::slice::from_ref(&cusip_mapping), true)
        .unwrap();
    let cusip_map = HashMap::from([("23282W605".to_string(), cusip_mapping)]);
    store
        .save_fund_13f_filings(
            fund.id,
            &[Fetched13fFiling {
                accession_number: "0001263508-26-000100".into(),
                period_of_report: today - Duration::days(45),
                filing_date: today - Duration::days(15),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![Fetched13fHolding {
                    cusip: "23282W605".into(),
                    put_call: PutCall::Equity,
                    issuer_name: "CYTOKINETICS INC".into(),
                    title_of_class: "COM NEW".into(),
                    shares: dec!(5_000_000),
                    value_usd: dec!(250_000_000),
                }],
            }],
            &cusip_map,
            &HashMap::new(),
        )
        .unwrap();

    let mock = Arc::new(
        MockResearchProvider::new()
            .with_pdufa_events(vec![DiscoveryPdufaEvent {
                event_key: "pdufa:cytk:test".into(),
                company_name: "Cytokinetics, Inc.".into(),
                ticker: Some("CYTK".into()),
                drug_name: Some("aficamten".into()),
                application_type: Some("NDA".into()),
                pdufa_date: today + Duration::days(30),
                headline: "Cytokinetics NDA PDUFA Target Action Date".into(),
                source: "Business Wire".into(),
                source_url: Some("https://www.businesswire.com/cytk".into()),
                published_at: now,
                fetched_at: now,
            }])
            .with_inflection_hits(vec![ClinicalTrialSearchHit {
                nct_id: "NCT06999001".into(),
                brief_title: "Phase 3 Study of Next-Gen Therapy".into(),
                sponsor: "Cytokinetics, Inc.".into(),
                phase: "PHASE3".into(),
                overall_status: "ACTIVE_NOT_RECRUITING".into(),
                conditions: vec!["Hypertrophic Cardiomyopathy".into()],
                interventions: vec!["aficamten".into()],
                enrollment: Some(300),
                primary_completion_date: Some(today + Duration::days(120)),
                primary_completion_precision: Some(DatePrecision::Exact),
                completion_date: None,
                protocol: Some(TrialProtocolDetails {
                    start_date: Some(today - Duration::days(300)),
                    allocation: Some("RANDOMIZED".into()),
                    ..Default::default()
                }),
            }])
            .with_conference_events(vec![DiscoveryConferenceEvent {
                event_key: "conf:nuvl:asco:test".into(),
                company_name: "Nuvalent, Inc.".into(),
                ticker: Some("NUVL".into()),
                conference_name: "ASCO".into(),
                presentation_type: Some("Late-Breaking Oral".into()),
                drug_name: Some("zidesamtinib".into()),
                event_date: today + Duration::days(45),
                date_precision: DatePrecision::Exact,
                date_label: (today + Duration::days(45)).to_string(),
                headline: "Nuvalent Announces Late-Breaking Oral at ASCO".into(),
                source: "GlobeNewswire".into(),
                source_url: Some("https://www.globenewswire.com/nuvl".into()),
                published_at: now,
                fetched_at: now,
            }]),
    );

    let services = ResearchServices {
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        press_releases: mock as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state);

    // 1. Sync market catalyst feeds
    let (status, sync_body) =
        send_json(&app, Method::POST, "/api/catalysts/market/sync", None).await;
    assert_eq!(status, StatusCode::OK, "sync failed: {sync_body}");
    assert_eq!(sync_body["synced_pdufa_count"].as_u64(), Some(1));
    assert_eq!(sync_body["synced_trials_count"].as_u64(), Some(1));
    assert_eq!(sync_body["synced_conferences_count"].as_u64(), Some(1));
    assert_eq!(sync_body["calendar"]["counts"]["total"].as_u64(), Some(3));
    assert_eq!(
        sync_body["calendar"]["counts"]["specialist_backed"].as_u64(),
        Some(2)
    );

    // 2. Filter by specialist_only=true + days=60 -> only CYTK PDUFA (30d)
    let (status, body) = send_json(
        &app,
        Method::GET,
        "/api/catalysts/market?specialist_only=true&days=60",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let events = body["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["ticker"].as_str(), Some("CYTK"));
    assert_eq!(events[0]["stage"].as_str(), Some("pdufa"));
    assert_eq!(events[0]["specialist_fund_count"].as_u64(), Some(1));
    assert_eq!(
        events[0]["specialist_funds"][0].as_str(),
        Some("Baker Bros")
    );

    // 3. Filter by stage=conference -> NUVL ASCO
    let (status, conf_body) = send_json(
        &app,
        Method::GET,
        "/api/catalysts/market?stage=conference",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let conf_events = conf_body["events"].as_array().unwrap();
    assert_eq!(conf_events.len(), 1);
    assert_eq!(conf_events[0]["ticker"].as_str(), Some("NUVL"));
    assert_eq!(conf_events[0]["conference_name"].as_str(), Some("ASCO"));
}
