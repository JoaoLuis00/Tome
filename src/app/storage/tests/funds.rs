use super::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use chrono::{NaiveDate, Utc};
use rust_decimal::dec;

#[test]
fn tracked_funds_13f_and_cusip_mapping_round_trip() {
    use std::collections::HashMap;

    use crate::domain::funds::{
        AmendmentType, CusipTickerMapping, FundCategory, PutCall, TrackedFund,
    };
    use crate::ids::TrackedFundId;
    use crate::research_data::{Fetched13fFiling, Fetched13fHolding};

    let store = Store::open_in_memory().unwrap();

    // Migration v9 pre-seeds 9 biotech specialist funds.
    let seeded = store.list_tracked_funds().unwrap();
    assert_eq!(seeded.len(), 9);
    let baker = store.find_tracked_fund("Baker Bros").unwrap().unwrap();
    assert_eq!(baker.cik, "0001263508");

    // Add a custom fund, update it, and check lookup by CIK.
    let custom = TrackedFund {
        id: TrackedFundId::new(),
        cik: "1234567".into(),
        name: "Custom Biotech Partners LP".into(),
        short_name: "Custom Bio".into(),
        category: FundCategory::HealthcareGeneralist,
        enabled: true,
        created_at: Utc::now(),
    };
    store.create_tracked_fund(&custom).unwrap();
    let loaded = store
        .get_tracked_fund_by_cik("0001234567")
        .unwrap()
        .unwrap();
    assert_eq!(loaded.short_name, "Custom Bio");

    let updated = store
        .update_tracked_fund(custom.id, None, Some("CustomBio"), None, Some(false))
        .unwrap()
        .unwrap();
    assert_eq!(updated.short_name, "CustomBio");
    assert!(!updated.enabled);

    // Register VKTX asset so relink_fund_holding_assets attaches asset_id.
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    // Manual CUSIP mapping is preserved when OpenFIGI tries to upsert with preserve_manual=true.
    let now = Utc::now();
    store
        .upsert_cusip_mappings(
            &[CusipTickerMapping {
                cusip: "92686J106".into(),
                ticker: Some("VKTX".into()),
                exchange: Some("NASDAQ".into()),
                figi: None,
                name: Some("Manual Viking".into()),
                source: "manual".into(),
                updated_at: now,
            }],
            false,
        )
        .unwrap();
    store
        .upsert_cusip_mappings(
            &[CusipTickerMapping {
                cusip: "92686J106".into(),
                ticker: Some("OTHER".into()),
                exchange: Some("US".into()),
                figi: Some("BBG123".into()),
                name: Some("OpenFIGI Overwrite Attempt".into()),
                source: "openfigi".into(),
                updated_at: now,
            }],
            true,
        )
        .unwrap();
    let map = store.list_all_cusip_mappings().unwrap();
    assert_eq!(map["92686J106"].ticker.as_deref(), Some("VKTX"));
    assert_eq!(map["92686J106"].source, "manual");

    // Persist 13F filings (base + amendment) idempotently.
    let fetched = vec![
        Fetched13fFiling {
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
        },
        Fetched13fFiling {
            accession_number: "0001263508-26-000002".into(),
            period_of_report: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
            filing_date: NaiveDate::from_ymd_opt(2026, 2, 20).unwrap(),
            is_amendment: true,
            amendment_type: Some(AmendmentType::NewHoldings),
            holdings: vec![Fetched13fHolding {
                cusip: "60770K107".into(),
                put_call: PutCall::Call,
                issuer_name: "MODERNA INC".into(),
                title_of_class: "COM".into(),
                shares: dec!(100_000),
                value_usd: dec!(5_000_000),
            }],
        },
    ];
    let mut t2a = HashMap::new();
    t2a.insert("VKTX".into(), vktx.id());
    assert_eq!(
        store
            .save_fund_13f_filings(baker.id, &fetched, &map, &t2a)
            .unwrap(),
        2
    );

    let filings = store.list_fund_13f_filings(baker.id).unwrap();
    assert_eq!(filings.len(), 2);
    let filing_ids: Vec<_> = filings.iter().map(|f| f.id).collect();
    let grouped = store
        .list_fund_13f_holdings_for_filings(&filing_ids)
        .unwrap();
    let base_filing = filings.iter().find(|f| !f.is_amendment).unwrap();
    assert_eq!(grouped[&base_filing.id][0].asset_id, Some(vktx.id()));

    // Clearing a CUSIP mapping unlinks stale fund_13f_holdings.asset_id via relink_fund_holding_assets.
    store
        .upsert_cusip_mappings(
            &[CusipTickerMapping {
                cusip: "92686J106".into(),
                ticker: None,
                exchange: None,
                figi: None,
                name: None,
                source: "manual".into(),
                updated_at: Utc::now(),
            }],
            false,
        )
        .unwrap();
    store.relink_fund_holding_assets().unwrap();
    let regrouped = store
        .list_fund_13f_holdings_for_filings(&filing_ids)
        .unwrap();
    assert_eq!(regrouped[&base_filing.id][0].asset_id, None);

    // save_fund_13f_filings normalizes CUSIPs, aggregates duplicates, and scopes accessions per fund.
    let dup_filing = vec![Fetched13fFiling {
        accession_number: "0001263508-26-000001".into(),
        period_of_report: NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
        filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
        is_amendment: false,
        amendment_type: None,
        holdings: vec![
            Fetched13fHolding {
                cusip: "92686j-106".into(),
                put_call: PutCall::Equity,
                issuer_name: "VIKING".into(),
                title_of_class: "COM".into(),
                shares: dec!(100),
                value_usd: dec!(1_000),
            },
            Fetched13fHolding {
                cusip: "92686J106".into(),
                put_call: PutCall::Equity,
                issuer_name: "VIKING".into(),
                title_of_class: "COM".into(),
                shares: dec!(250),
                value_usd: dec!(2_500),
            },
        ],
    }];
    store
        .save_fund_13f_filings(custom.id, &dup_filing, &HashMap::new(), &HashMap::new())
        .unwrap();
    // Baker Bros's original filing with the same accession number was NOT hijacked.
    assert_eq!(store.list_fund_13f_filings(baker.id).unwrap().len(), 2);
    let custom_filings = store.list_fund_13f_filings(custom.id).unwrap();
    assert_eq!(custom_filings.len(), 1);
    assert_eq!(custom_filings[0].total_value_usd, dec!(3_500));
    let custom_rows = store.list_fund_13f_holdings(custom_filings[0].id).unwrap();
    assert_eq!(custom_rows.len(), 1);
    assert_eq!(custom_rows[0].cusip, "92686J106");
    assert_eq!(custom_rows[0].shares, dec!(350));

    // Deleting custom fund succeeds.
    assert!(store.delete_tracked_fund(custom.id).unwrap());
    assert!(store.get_tracked_fund(custom.id).unwrap().is_none());
}
