use std::sync::Arc;

use chrono::{Duration, Utc};
use clap::Parser;
use rust_decimal::dec;

use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::discovery::DiscoveryPdufaEvent;
use crate::domain::funds::{CusipTickerMapping, FundCategory, PutCall, TrackedFund};
use crate::domain::market_calendar::DiscoveryConferenceEvent;
use crate::domain::research::DatePrecision;
use crate::ids::TrackedFundId;
use crate::market_data::MockProvider;
use crate::research_data::{
    ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, MockResearchProvider,
    PressReleaseProvider,
};

use super::{Cli, execute_with_research};

#[tokio::test]
async fn cli_catalysts_market_sync_and_specialist_stage_filters() {
    let store = Store::open_in_memory().unwrap();
    let today = Utc::now().date_naive();
    let now = Utc::now();

    let fund = match store.get_tracked_fund_by_cik("0001346824").unwrap() {
        Some(existing) => existing,
        None => {
            let f = TrackedFund {
                id: TrackedFundId::new(),
                cik: "0001346824".into(),
                name: "RA Capital Management, L.P.".into(),
                short_name: "RA Capital".into(),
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
        cusip: "670703107".into(),
        ticker: Some("NUVL".into()),
        exchange: Some("NASDAQ".into()),
        name: Some("NUVALENT INC".into()),
        figi: None,
        source: "test".into(),
        updated_at: now,
    };
    store
        .upsert_cusip_mappings(std::slice::from_ref(&cusip_mapping), true)
        .unwrap();
    let cusip_map = HashMap::from([("670703107".to_string(), cusip_mapping)]);
    store
        .save_fund_13f_filings(
            fund.id,
            &[Fetched13fFiling {
                accession_number: "0001346824-26-000101".into(),
                period_of_report: today - Duration::days(45),
                filing_date: today - Duration::days(15),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![Fetched13fHolding {
                    cusip: "670703107".into(),
                    put_call: PutCall::Equity,
                    issuer_name: "NUVALENT INC".into(),
                    title_of_class: "CL A".into(),
                    shares: dec!(1_000_000),
                    value_usd: dec!(85_000_000),
                }],
            }],
            &cusip_map,
            &HashMap::new(),
        )
        .unwrap();

    let mock = Arc::new(
        MockResearchProvider::new()
            .with_pdufa_events(vec![DiscoveryPdufaEvent {
                event_key: "pdufa:unbacked:cli".into(),
                company_name: "SmallBio Inc.".into(),
                ticker: Some("SMBO".into()),
                drug_name: Some("SB-101".into()),
                application_type: Some("NDA".into()),
                pdufa_date: today + Duration::days(20),
                headline: "SmallBio NDA PDUFA Date".into(),
                source: "GlobeNewswire".into(),
                source_url: None,
                published_at: now,
                fetched_at: now,
            }])
            .with_conference_events(vec![DiscoveryConferenceEvent {
                event_key: "conf:nuvl:esmo:cli".into(),
                company_name: "Nuvalent, Inc.".into(),
                ticker: Some("NUVL".into()),
                conference_name: "ESMO".into(),
                presentation_type: Some("Late-Breaking Oral".into()),
                drug_name: Some("zidesamtinib".into()),
                event_date: today + Duration::days(35),
                date_precision: DatePrecision::Exact,
                date_label: (today + Duration::days(35)).to_string(),
                headline: "Nuvalent Announces Late-Breaking Oral at ESMO".into(),
                source: "GlobeNewswire".into(),
                source_url: None,
                published_at: now,
                fetched_at: now,
            }]),
    );
    let research = ResearchServices {
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        press_releases: mock as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };

    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from([
            "tome",
            "--compact",
            "catalysts",
            "--market",
            "--sync",
            "--specialist-only",
            "--stage",
            "conference",
            "--summary",
            "--json",
        ])
        .unwrap(),
        &store,
        &MockProvider::new(),
        &research,
        &mut buf,
    )
    .await
    .unwrap();

    let val: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    let events = val["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["ticker"].as_str(), Some("NUVL"));
    assert_eq!(events[0]["conference"].as_str(), Some("ESMO"));
    assert_eq!(
        events[0]["specialist_funds"][0].as_str(),
        Some("RA Capital")
    );
}
