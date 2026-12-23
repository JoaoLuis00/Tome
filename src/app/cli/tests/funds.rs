use super::Cli;
use crate::app::storage::Store;
use crate::market_data::MockProvider;
use clap::Parser;
use rust_decimal::dec;

#[tokio::test]
async fn cli_funds_list_add_sync_and_consensus() {
    use std::sync::Arc;

    use chrono::{NaiveDate, Utc};

    use super::execute_with_research;
    use crate::app::server::ResearchServices;
    use crate::domain::funds::{CusipTickerMapping, PutCall};
    use crate::research_data::{
        ClinicalTrialsProvider, Fetched13fFiling, Fetched13fHolding, FilingsProvider,
        InstitutionalHoldingsProvider, MockResearchProvider, NoopAnalystRatingsProvider,
        XbrlFinancialsProvider,
    };

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeCliTest cli@example.com")
        .unwrap();

    let mock = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_13f_filings(
                "0001263508",
                vec![Fetched13fFiling {
                    accession_number: "0001263508-26-000001".into(),
                    period_of_report: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
                    filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
                    is_amendment: false,
                    amendment_type: None,
                    holdings: vec![Fetched13fHolding {
                        cusip: "92686J106".into(),
                        put_call: PutCall::Equity,
                        issuer_name: "VIKING THERAPEUTICS INC".into(),
                        title_of_class: "COM".into(),
                        shares: dec!(2_500_000),
                        value_usd: dec!(150_000_000),
                    }],
                }],
            )
            .with_cusip_mapping(CusipTickerMapping {
                cusip: "92686J106".into(),
                ticker: Some("VKTX".into()),
                exchange: Some("US".into()),
                figi: None,
                name: Some("VIKING THERAPEUTICS".into()),
                source: "openfigi".into(),
                updated_at: Utc::now(),
            }),
    );

    let services = ResearchServices {
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        xbrl: Arc::clone(&mock) as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: Arc::clone(&mock) as Arc<dyn ClinicalTrialsProvider>,
        institutional_holdings: mock as Arc<dyn InstitutionalHoldingsProvider>,
        ..ResearchServices::default()
    };

    // 1. `tome funds list`
    let list_cli = Cli::try_parse_from(["tome", "funds", "list"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(list_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("Baker Bros"));
    assert!(out.contains("0001263508"));

    // 2. `tome funds add`
    let add_cli = Cli::try_parse_from([
        "tome",
        "funds",
        "add",
        "--cik",
        "1657335",
        "--name",
        "Avidity Partners LP",
        "--short-name",
        "Avidity",
    ])
    .unwrap();
    let mut buf = Vec::new();
    execute_with_research(add_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("0001657335"));

    // 3. `tome funds sync --fund "Baker Bros"`
    let sync_cli = Cli::try_parse_from(["tome", "funds", "sync", "--fund", "Baker Bros"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(sync_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("1 filings (1 quarters)"));
    assert!(out.contains("1 CUSIPs mapped"));

    // 4. `tome funds consensus`
    let cons_cli = Cli::try_parse_from(["tome", "funds", "consensus"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(cons_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap();
    let out = String::from_utf8(buf).unwrap();
    assert!(out.contains("VKTX"));
    assert!(out.contains("Baker Bros"));

    // 5. `tome funds list --json` includes filing_count & latest_period
    let list_json_cli = Cli::try_parse_from(["tome", "funds", "list", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        list_json_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let list_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    let baker_entry = list_json
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["short_name"] == "Baker Bros")
        .unwrap();
    assert_eq!(baker_entry["filing_count"], 1);
    assert_eq!(baker_entry["latest_period"], "2025-12-31");

    // 6. Ambiguous `--fund` substring fails instead of picking first alphabetical match
    let ambig_cli = Cli::try_parse_from(["tome", "funds", "sync", "--fund", "Advisors"]).unwrap();
    let mut buf = Vec::new();
    let err = execute_with_research(ambig_cli, &store, &MockProvider::new(), &services, &mut buf)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("ambiguous"));

    // 7. Multi-fund `tome funds sync --json` continues past missing-CIK failures and outputs valid JSON
    let sync_all_cli = Cli::try_parse_from(["tome", "funds", "sync", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        sync_all_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let sync_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    let arr = sync_json.as_array().unwrap();
    assert!(
        arr.iter()
            .any(|item| item["short_name"] == "Baker Bros" && item["error"].is_null())
    );
    assert!(arr.iter().any(|item| item["error"].is_string()));

    // 8. When no enabled funds exist, `tome funds sync --json` outputs valid `[]`
    for f in store.list_tracked_funds().unwrap() {
        store
            .update_tracked_fund(f.id, None, None, None, Some(false))
            .unwrap();
    }
    let empty_sync_cli = Cli::try_parse_from(["tome", "funds", "sync", "--json"]).unwrap();
    let mut buf = Vec::new();
    execute_with_research(
        empty_sync_cli,
        &store,
        &MockProvider::new(),
        &services,
        &mut buf,
    )
    .await
    .unwrap();
    let empty_json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(empty_json, serde_json::json!([]));
}
