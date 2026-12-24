use super::{Store, d, sample_asset};
use crate::domain::funds::{AmendmentType, CusipTickerMapping, FundCategory, PutCall, TrackedFund};
use crate::ids::TrackedFundId;
use crate::research_data::{Fetched13fFiling, Fetched13fHolding};
use chrono::Utc;
use rust_decimal::dec;
use std::collections::HashMap;

#[test]
fn tracked_funds_13f_and_cusip_mapping_round_trip() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.list_tracked_funds().unwrap().len(), 9);
    let baker = store.find_tracked_fund("Baker Bros").unwrap().unwrap();
    assert_eq!(baker.cik, "0001263508");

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
    assert_eq!(
        store
            .get_tracked_fund_by_cik("0001234567")
            .unwrap()
            .unwrap()
            .short_name,
        "Custom Bio"
    );
    let upd = store
        .update_tracked_fund(custom.id, None, Some("CustomBio"), None, Some(false))
        .unwrap()
        .unwrap();
    assert!((upd.short_name == "CustomBio") && !upd.enabled);

    let vktx = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&vktx).unwrap();
    let now = Utc::now();
    let mk_map = |ticker: Option<&str>, ex: Option<&str>, figi: Option<&str>, src: &str| {
        vec![CusipTickerMapping {
            cusip: "92686J106".into(),
            ticker: ticker.map(Into::into),
            exchange: ex.map(Into::into),
            figi: figi.map(Into::into),
            name: None,
            source: src.into(),
            updated_at: now,
        }]
    };
    store
        .upsert_cusip_mappings(&mk_map(Some("VKTX"), Some("NASDAQ"), None, "manual"), false)
        .unwrap();
    store
        .upsert_cusip_mappings(
            &mk_map(Some("OTHER"), Some("US"), Some("BBG123"), "openfigi"),
            true,
        )
        .unwrap();
    let map = store.list_all_cusip_mappings().unwrap();
    assert_eq!(
        (
            map["92686J106"].ticker.as_deref(),
            map["92686J106"].source.as_str()
        ),
        (Some("VKTX"), "manual")
    );

    let fetched = vec![
        Fetched13fFiling {
            accession_number: "0001263508-26-000001".into(),
            period_of_report: d(2025, 12, 31),
            filing_date: d(2026, 2, 14),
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
            period_of_report: d(2025, 12, 31),
            filing_date: d(2026, 2, 20),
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
    assert_eq!(
        store
            .save_fund_13f_filings(
                baker.id,
                &fetched,
                &map,
                &HashMap::from([("VKTX".into(), vktx.id())])
            )
            .unwrap(),
        2
    );

    let filings = store.list_fund_13f_filings(baker.id).unwrap();
    assert_eq!(filings.len(), 2);
    let filing_ids: Vec<_> = filings.iter().map(|f| f.id).collect();
    let base_id = filings.iter().find(|f| !f.is_amendment).unwrap().id;
    assert_eq!(
        store
            .list_fund_13f_holdings_for_filings(&filing_ids)
            .unwrap()[&base_id][0]
            .asset_id,
        Some(vktx.id())
    );

    store
        .upsert_cusip_mappings(&mk_map(None, None, None, "manual"), false)
        .unwrap();
    store.relink_fund_holding_assets().unwrap();
    assert_eq!(
        store
            .list_fund_13f_holdings_for_filings(&filing_ids)
            .unwrap()[&base_id][0]
            .asset_id,
        None
    );

    let dup_filing = vec![Fetched13fFiling {
        accession_number: "0001263508-26-000001".into(),
        period_of_report: d(2025, 12, 31),
        filing_date: d(2026, 2, 14),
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
    assert_eq!(store.list_fund_13f_filings(baker.id).unwrap().len(), 2);
    let custom_filings = store.list_fund_13f_filings(custom.id).unwrap();
    assert_eq!(
        (custom_filings.len(), custom_filings[0].total_value_usd),
        (1, dec!(3_500))
    );
    let rows = store.list_fund_13f_holdings(custom_filings[0].id).unwrap();
    assert_eq!(
        (rows.len(), rows[0].cusip.as_str(), rows[0].shares),
        (1, "92686J106", dec!(350))
    );
    assert!(
        store.delete_tracked_fund(custom.id).unwrap()
            && store.get_tracked_fund(custom.id).unwrap().is_none()
    );
}
