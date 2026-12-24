use std::sync::Arc;

use chrono::{NaiveDate, Utc};
use rust_decimal::dec;

use super::{
    cusip_mapping, eq_holding, exec_res_err, exec_res_json, exec_res_ok, filing_13f, mock_services,
};
use crate::app::storage::Store;
use crate::domain::funds::CusipTickerMapping;
use crate::market_data::MockProvider;
use crate::research_data::MockResearchProvider;

#[tokio::test]
async fn cli_funds_list_add_sync_and_consensus() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeCliTest cli@example.com")
        .unwrap();

    let mut mapping = cusip_mapping("92686J106", "VKTX", "VIKING THERAPEUTICS", "openfigi");
    mapping.exchange = Some("US".into());
    mapping.updated_at = Utc::now();
    let mock = Arc::new(
        MockResearchProvider::new()
            .require_user_agent(true)
            .with_13f_filings(
                "0001263508",
                vec![filing_13f(
                    "0001263508-26-000001",
                    NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
                    NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
                    vec![eq_holding(
                        "92686J106",
                        "VIKING THERAPEUTICS INC",
                        dec!(2_500_000),
                        dec!(150_000_000),
                    )],
                )],
            )
            .with_cusip_mapping(CusipTickerMapping { ..mapping }),
    );
    let services = mock_services(mock);
    let p = MockProvider::new();

    // 1. `tome funds list`
    let out = exec_res_ok(&store, &p, &services, &["tome", "funds", "list"]).await;
    assert!(out.contains("Baker Bros") && out.contains("0001263508"));

    // 2. `tome funds add`
    let out = exec_res_ok(
        &store,
        &p,
        &services,
        &[
            "tome",
            "funds",
            "add",
            "--cik",
            "1657335",
            "--name",
            "Avidity Partners LP",
            "--short-name",
            "Avidity",
        ],
    )
    .await;
    assert!(out.contains("0001657335"));

    // 3. `tome funds sync --fund "Baker Bros"`
    let out = exec_res_ok(
        &store,
        &p,
        &services,
        &["tome", "funds", "sync", "--fund", "Baker Bros"],
    )
    .await;
    assert!(out.contains("1 filings (1 quarters)") && out.contains("1 CUSIPs mapped"));

    // 4. `tome funds consensus`
    let out = exec_res_ok(&store, &p, &services, &["tome", "funds", "consensus"]).await;
    assert!(out.contains("VKTX") && out.contains("Baker Bros"));

    // 5. `tome funds list --json` includes filing_count & latest_period
    let list_json =
        exec_res_json(&store, &p, &services, &["tome", "funds", "list", "--json"]).await;
    let baker_entry = list_json
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["short_name"] == "Baker Bros")
        .unwrap();
    assert_eq!(baker_entry["filing_count"], 1);
    assert_eq!(baker_entry["latest_period"], "2025-12-31");

    // 6. Ambiguous `--fund` substring fails instead of picking first alphabetical match
    let err = exec_res_err(
        &store,
        &p,
        &services,
        &["tome", "funds", "sync", "--fund", "Advisors"],
    )
    .await;
    assert!(err.to_string().contains("ambiguous"));

    // 7. Multi-fund `tome funds sync --json` continues past missing-CIK failures and outputs valid JSON
    let sync_json =
        exec_res_json(&store, &p, &services, &["tome", "funds", "sync", "--json"]).await;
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
    let empty_json =
        exec_res_json(&store, &p, &services, &["tome", "funds", "sync", "--json"]).await;
    assert_eq!(empty_json, serde_json::json!([]));
}
