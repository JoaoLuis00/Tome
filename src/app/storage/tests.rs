use std::collections::BTreeMap;

use chrono::{NaiveDate, Utc};
use rust_decimal::dec;

use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::market_data::{AssetFundamentals, Candle, QuoteSummary};

use super::Store;

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn sample_asset(ticker: &str, exchange: &str) -> Asset {
    Asset::new(
        Ticker::new(ticker),
        format!("{ticker} Corp."),
        exchange,
        Currency::Usd,
        AssetType::Stock,
    )
}

fn apple() -> Asset {
    Asset::new(
        Ticker::new("AAPL"),
        "Apple Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    )
}

fn vwce() -> Asset {
    Asset::new(
        Ticker::new("VWCE"),
        "Vanguard FTSE All-World",
        "XETRA",
        Currency::Eur,
        AssetType::Etf,
    )
    .with_yahoo_symbol("VWCE.DE")
    .with_isin("IE00BK5BQT80")
}

#[test]
fn default_portfolio_is_created_once_with_usd() {
    let store = store();
    let first = store.get_or_create_default_portfolio().unwrap();
    let second = store.get_or_create_default_portfolio().unwrap();

    assert_eq!(first, second);
    assert_eq!(first.name(), "Default");
    assert_eq!(first.base_currency(), Currency::Usd);
}

#[test]
fn assets_round_trip_with_yahoo_symbol_and_isin() {
    let store = store();
    let asset = vwce().with_classification(
        Some("Broad Market".to_string()),
        None,
        Some("IE".to_string()),
    );

    store.upsert_asset(&asset).unwrap();

    assert_eq!(store.get_asset(asset.id()).unwrap(), Some(asset.clone()));
    assert_eq!(
        store.find_assets_by_ticker("vwce").unwrap(),
        vec![asset.clone()]
    );
    assert_eq!(
        store.find_asset_by_yahoo_symbol("vwce.de").unwrap(),
        Some(asset)
    );
}

#[test]
fn duplicate_ticker_and_exchange_is_rejected_by_unique_constraint() {
    let store = store();
    store.upsert_asset(&apple()).unwrap();
    assert!(store.upsert_asset(&apple()).is_err());
}

#[test]
fn all_transaction_variants_and_fx_rate_round_trip() {
    let store = store();
    let p = store.get_or_create_default_portfolio().unwrap();
    let a = vwce();
    store.upsert_asset(&a).unwrap();

    let txs = vec![
        Transaction::new(
            p.id(),
            a.id(),
            NaiveDate::from_ymd_opt(2024, 1, 10).unwrap(),
            TransactionType::buy_with_fee(dec!(10), dec!(100), dec!(2.50)).unwrap(),
            Some("initial".to_string()),
        )
        .unwrap()
        .with_fx_rate(dec!(1.09))
        .unwrap(),
        Transaction::new(
            p.id(),
            a.id(),
            NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
            TransactionType::dividend(dec!(25.00), dec!(3.75)).unwrap(),
            None,
        )
        .unwrap()
        .with_fx_rate(dec!(1.08))
        .unwrap(),
        Transaction::new(
            p.id(),
            a.id(),
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
            TransactionType::split(dec!(4)).unwrap(),
            None,
        )
        .unwrap(),
        Transaction::new(
            p.id(),
            a.id(),
            NaiveDate::from_ymd_opt(2024, 4, 20).unwrap(),
            TransactionType::sell_with_fee(dec!(5), dec!(30), dec!(1.00)).unwrap(),
            Some("trim".to_string()),
        )
        .unwrap()
        .with_fx_rate(dec!(1.07))
        .unwrap(),
    ];

    for tx in &txs {
        store.upsert_transaction(tx).unwrap();
    }

    assert_eq!(store.list_transactions(Some(p.id()), None).unwrap(), txs);
}

#[test]
fn deleting_referenced_asset_is_blocked_by_foreign_key() {
    let store = store();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let asset = apple();
    store.upsert_asset(&asset).unwrap();

    let tx = Transaction::new(
        portfolio.id(),
        asset.id(),
        NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
        TransactionType::buy(dec!(1), dec!(100)).unwrap(),
        None,
    )
    .unwrap();
    store.upsert_transaction(&tx).unwrap();

    assert!(store.delete_asset(asset.id()).is_err());
}

#[test]
fn price_cache_upserts_and_reads_back() {
    let store = store();
    let t1 = Utc::now();
    store
        .upsert_cached_price("vwce.de", dec!(123.45), t1)
        .unwrap();

    let cached = store.get_cached_price("VWCE.DE").unwrap().unwrap();
    assert_eq!(cached.symbol, "VWCE.DE");
    assert_eq!(cached.price, dec!(123.45));
    assert_eq!(cached.as_of, t1);
}

#[test]
fn quote_candle_cache_and_watchlist_round_trip() {
    let store = store();
    let a = apple();
    let v = vwce();
    store.upsert_asset(&a).unwrap();
    store.upsert_asset(&v).unwrap();

    let t = Utc::now();
    let quote = QuoteSummary::from_price("AAPL", dec!(228.45), t).with_previous_close(dec!(225));
    store.upsert_cached_quote("AAPL", &quote).unwrap();
    let read_q = store.get_cached_quote("aapl").unwrap().unwrap();
    assert_eq!(read_q.price, dec!(228.45));
    assert_eq!(read_q.day_change, Some(dec!(3.45)));
    assert_eq!(read_q.day_change_pct, Some(dec!(1.53)));

    let candles = vec![Candle {
        timestamp: 1_700_000_000,
        open: dec!(220),
        high: dec!(230),
        low: dec!(219),
        close: dec!(228.45),
        volume: 1_000_000,
    }];
    store
        .upsert_cached_candles("AAPL", "1y", &candles, t)
        .unwrap();
    let read_c = store.get_cached_candles("AAPL", "1y").unwrap().unwrap();
    assert_eq!(read_c.candles, candles);
    assert_eq!(read_c.as_of, t);

    let mut fund = AssetFundamentals::empty("AAPL", t);
    fund.market_cap = Some(3_450_000_000_000);
    fund.trailing_pe = Some(dec!(34.12));
    fund.forward_pe = Some(dec!(28.50));
    store.upsert_cached_fundamentals("aapl", &fund).unwrap();
    let read_f = store.get_cached_fundamentals("AAPL").unwrap().unwrap();
    assert_eq!(read_f, fund);

    store.add_to_watchlist(a.id()).unwrap();
    store.add_to_watchlist(v.id()).unwrap();
    store.add_to_watchlist(a.id()).unwrap(); // idempotent
    assert_eq!(store.list_watchlist().unwrap(), vec![a.clone(), v.clone()]);

    assert!(store.remove_from_watchlist(a.id()).unwrap());
    assert!(!store.remove_from_watchlist(a.id()).unwrap());
    assert_eq!(store.list_watchlist().unwrap(), vec![v]);
}

#[test]
fn daily_price_cache_widens_meta_range_and_filters_by_date() {
    let store = store();
    let d1 = NaiveDate::from_ymd_opt(2024, 6, 3).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2024, 6, 4).unwrap();
    let d3 = NaiveDate::from_ymd_opt(2024, 6, 10).unwrap();
    let d4 = NaiveDate::from_ymd_opt(2024, 6, 11).unwrap();
    let t1 = Utc::now();

    store
        .upsert_daily_prices(
            "aapl",
            &BTreeMap::from([(d1, dec!(190.5)), (d2, dec!(192.0))]),
            d1,
            d2,
            t1,
        )
        .unwrap();

    let t2 = t1 + chrono::Duration::minutes(5);
    store
        .upsert_daily_prices(
            "AAPL",
            &BTreeMap::from([(d3, dec!(195.25)), (d4, dec!(207.15))]),
            d3,
            d4,
            t2,
        )
        .unwrap();

    let meta = store.get_daily_price_meta("aapl").unwrap().unwrap();
    assert_eq!(meta.symbol, "AAPL");
    assert_eq!(meta.earliest_date, d1);
    assert_eq!(meta.latest_date, d4);
    assert_eq!(meta.as_of, t2);

    let subset = store.get_daily_prices("AAPL", d2, d3).unwrap();
    assert_eq!(
        subset,
        BTreeMap::from([(d2, dec!(192.0)), (d3, dec!(195.25))])
    );
}

#[test]
fn migration_v5_to_v6_preserves_existing_watchlist_items() {
    use rusqlite::{Connection, params};

    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE portfolios (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, base_currency TEXT NOT NULL);
         CREATE TABLE assets (
             id TEXT PRIMARY KEY, ticker TEXT NOT NULL, exchange TEXT NOT NULL, name TEXT NOT NULL,
             currency TEXT NOT NULL, asset_type TEXT NOT NULL, yahoo_symbol TEXT, isin TEXT,
             sector TEXT, industry TEXT, country TEXT, UNIQUE(ticker, exchange)
         );
         CREATE TABLE watchlist_items (
             asset_id TEXT PRIMARY KEY REFERENCES assets(id) ON DELETE CASCADE,
             position INTEGER NOT NULL DEFAULT 0,
             added_at TEXT NOT NULL
         );
         PRAGMA user_version = 5;",
    )
    .unwrap();

    let asset = sample_asset("VKTX", "NASDAQ");
    conn.execute(
        "INSERT INTO assets (id, ticker, exchange, name, currency, asset_type)
         VALUES (?1, 'VKTX', 'NASDAQ', 'Viking Therapeutics', 'USD', 'stock')",
        params![asset.id().to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO watchlist_items (asset_id, position, added_at)
         VALUES (?1, 3, '2026-01-01T00:00:00+00:00')",
        params![asset.id().to_string()],
    )
    .unwrap();

    super::migrations::migrate(&conn).unwrap();
    let store = Store { conn };

    let watchlists = store.list_watchlists().unwrap();
    assert_eq!(watchlists.len(), 1);
    assert_eq!(watchlists[0].name, "Watchlist");

    let members = store.list_watchlist_members(watchlists[0].id).unwrap();
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].id(), asset.id());

    // Legacy watchlist_items table was dropped cleanly.
    let legacy_exists: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='watchlist_items'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(legacy_exists, 0);
}

#[test]
fn research_foundation_storage_round_trip() {
    use crate::domain::research::{
        AnalystAction, AnalystRating, AssetThesis, Conviction, NoteCategory, ResearchNote,
        ThesisStance,
    };
    use crate::ids::{AnalystRatingId, ResearchNoteId};
    use crate::market_data::AssetFundamentals;

    let store = store();
    let vktx = sample_asset("VKTX", "NASDAQ");
    let mrna = sample_asset("MRNA", "NASDAQ");
    store.upsert_asset(&vktx).unwrap();
    store.upsert_asset(&mrna).unwrap();

    // Multiple watchlists
    let bio = store.create_watchlist("Biotech Core").unwrap();
    store.add_watchlist_member(bio.id, vktx.id()).unwrap();
    store.add_watchlist_member(bio.id, mrna.id()).unwrap();
    assert_eq!(store.list_watchlist_members(bio.id).unwrap().len(), 2);
    assert!(store.rename_watchlist(bio.id, "Biotech Focus").unwrap());
    assert_eq!(
        store.get_watchlist(bio.id).unwrap().unwrap().name,
        "Biotech Focus"
    );

    // Living thesis upsert
    let thesis = AssetThesis {
        asset_id: vktx.id(),
        stance: ThesisStance::Bullish,
        conviction: Conviction::High,
        fair_value: Some(dec!(85.50)),
        body_md: "## Overview\nDual GLP-1/GIP agonist.".into(),
        updated_at: Utc::now(),
    };
    store.upsert_thesis(&thesis).unwrap();
    let loaded_thesis = store.get_thesis(vktx.id()).unwrap().unwrap();
    assert_eq!(loaded_thesis.stance, ThesisStance::Bullish);
    assert_eq!(loaded_thesis.fair_value, Some(dec!(85.50)));

    // Dated research journal with category filter
    let now = Utc::now();
    let n1 = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id: vktx.id(),
        note_date: NaiveDate::from_ymd_opt(2026, 2, 10).unwrap(),
        category: NoteCategory::TrialData,
        title: "Phase 2 VENTURE readout".into(),
        body_md: "Strong weight loss efficacy.".into(),
        filing_accession: None,
        program_id: None,
        catalyst_id: None,
        created_at: now,
        updated_at: now,
    };
    let n2 = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id: vktx.id(),
        note_date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
        category: NoteCategory::Filing,
        title: "10-K review".into(),
        body_md: "Cash runway > 24m.".into(),
        filing_accession: Some("0001234-26-000001".into()),
        program_id: None,
        catalyst_id: None,
        created_at: now,
        updated_at: now,
    };
    store.upsert_research_note(&n1).unwrap();
    store.upsert_research_note(&n2).unwrap();
    let all_notes = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!(all_notes.len(), 2);
    assert_eq!(all_notes[0].id, n2.id); // newer note_date first
    let trial_notes = store
        .list_research_notes(vktx.id(), Some(NoteCategory::TrialData))
        .unwrap();
    assert_eq!(trial_notes.len(), 1);
    assert_eq!(trial_notes[0].id, n1.id);

    // Analyst ratings: manual row + external provider upsert safety
    let manual = AnalystRating {
        id: AnalystRatingId::new(),
        asset_id: vktx.id(),
        firm: "Leerink Partners".into(),
        rating: "Outperform".into(),
        action: AnalystAction::Reiterated,
        price_target: Some(dec!(95)),
        prior_price_target: Some(dec!(90)),
        rating_date: NaiveDate::from_ymd_opt(2026, 3, 2).unwrap(),
        source: "manual".into(),
        external_id: None,
        notes: Some("Raised PT after competitor update".into()),
        created_at: now,
    };
    let vendor_v1 = AnalystRating {
        id: AnalystRatingId::new(),
        asset_id: vktx.id(),
        firm: "Jefferies".into(),
        rating: "Buy".into(),
        action: AnalystAction::Maintained,
        price_target: Some(dec!(100)),
        prior_price_target: None,
        rating_date: NaiveDate::from_ymd_opt(2026, 3, 3).unwrap(),
        source: "fmp".into(),
        external_id: Some("ext-42".into()),
        notes: None,
        created_at: now,
    };
    let mut vendor_v2 = vendor_v1.clone();
    vendor_v2.id = AnalystRatingId::new();
    vendor_v2.price_target = Some(dec!(110));

    store.upsert_analyst_rating(&manual).unwrap();
    store.upsert_analyst_rating(&vendor_v1).unwrap();
    store.upsert_analyst_rating(&vendor_v2).unwrap();

    let ratings = store.list_analyst_ratings(vktx.id()).unwrap();
    assert_eq!(ratings.len(), 2);
    assert_eq!(ratings[0].firm, "Jefferies");
    assert_eq!(ratings[0].price_target, Some(dec!(110)));
    assert_eq!(ratings[1].firm, "Leerink Partners");

    // Settings
    store
        .set_setting("sec_user_agent", "TomeResearch me@example.com")
        .unwrap();
    assert_eq!(
        store.get_setting("sec_user_agent").unwrap().as_deref(),
        Some("TomeResearch me@example.com")
    );

    // Legacy fundamentals_cache JSON without analyst consensus fields deserializes cleanly
    let legacy_json = r#"{
        "symbol": "VKTX",
        "market_cap": 5000000000,
        "trailing_pe": null,
        "forward_pe": null,
        "trailing_eps": null,
        "dividend_yield_pct": null,
        "beta": "1.15",
        "price_to_book": null,
        "price_to_sales": null,
        "profit_margin_pct": null,
        "revenue_growth_pct": null,
        "average_volume": 1200000,
        "sector": "Healthcare",
        "industry": "Biotechnology",
        "as_of": "2026-01-01T00:00:00Z"
    }"#;
    let parsed: AssetFundamentals = serde_json::from_str(legacy_json).unwrap();
    assert_eq!(parsed.symbol, "VKTX");
    assert_eq!(parsed.target_mean, None);
    assert_eq!(parsed.analyst_count, None);
}

#[test]
fn migration_v7_external_ids_filings_and_biotech_financials_merge() {
    use crate::domain::research::{
        AssetExternalId, BiotechFinancials, FilingCategory, PROVIDER_SEC_CIK, SecFiling,
    };
    use crate::research_data::XbrlFinancialsSnapshot;

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    // External ID upsert & lookup
    let now = Utc::now();
    let ext = AssetExternalId {
        asset_id: vktx.id(),
        provider: PROVIDER_SEC_CIK.into(),
        external_id: "0001607678".into(),
        metadata_json: Some(r#"{"entity_name":"Viking Therapeutics, Inc."}"#.into()),
        synced_at: now,
    };
    store.upsert_asset_external_id(&ext).unwrap();
    assert_eq!(
        store
            .get_asset_external_id(vktx.id(), PROVIDER_SEC_CIK)
            .unwrap()
            .unwrap()
            .external_id,
        "0001607678"
    );

    // Filings batch upsert counts newly inserted rows and deduplicates re-syncs
    let f1 = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000010".into(),
        form_type: "10-Q".into(),
        category: FilingCategory::Financial,
        filing_date: NaiveDate::from_ymd_opt(2026, 4, 28).unwrap(),
        report_date: NaiveDate::from_ymd_opt(2026, 3, 31),
        primary_document: Some("vktx-20260331.htm".into()),
        description: Some("Form 10-Q".into()),
        sec_url:
            "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000010/vktx-20260331.htm"
                .into(),
        source: "sec_edgar".into(),
        items: Vec::new(),
    };
    let f2 = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000015".into(),
        form_type: "S-3ASR".into(),
        category: FilingCategory::Dilution,
        filing_date: NaiveDate::from_ymd_opt(2026, 5, 2).unwrap(),
        report_date: None,
        primary_document: Some("s3asr.htm".into()),
        description: Some("Automatic shelf registration".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000015/s3asr.htm"
            .into(),
        source: "sec_edgar".into(),
        items: Vec::new(),
    };

    assert_eq!(
        store
            .upsert_sec_filings_batch(&[f1.clone(), f2.clone()])
            .unwrap(),
        2
    );
    assert_eq!(store.upsert_sec_filings_batch(&[f1, f2]).unwrap(), 0);

    let all = store.list_sec_filings(vktx.id(), None, None).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].form_type, "S-3ASR");
    let dilution = store
        .list_sec_filings(vktx.id(), Some(FilingCategory::Dilution), None)
        .unwrap();
    assert_eq!(dilution.len(), 1);
    assert_eq!(
        store.count_sec_filings_by_asset().unwrap().get(&vktx.id()),
        Some(&2)
    );

    // Save manual pro-forma override first, then merge XBRL — overrides MUST survive!
    let mut manual = BiotechFinancials::empty(vktx.id(), "USD");
    manual.override_cash = Some(dec!(950_000_000));
    manual.stated_runway_note = Some("Guides into 2029".into());
    manual.shelf_atm_notes = Some("$500M S-3ASR shelf".into());
    manual.override_updated_at = Some(now);
    store.upsert_biotech_financials(&manual).unwrap();

    let snap = XbrlFinancialsSnapshot {
        cik: "0001607678".into(),
        entity_name: Some("Viking Therapeutics, Inc.".into()),
        reporting_currency: "USD".into(),
        cash_and_equivalents: Some(dec!(200_000_000)),
        marketable_securities: Some(dec!(600_000_000)),
        total_debt: Some(dec!(40_000_000)),
        quarterly_operating_burn: Some(dec!(45_000_000)),
        rd_expense_ttm: Some(dec!(140_000_000)),
        shares_outstanding: Some(dec!(112_000_000)),
        shares_1y_ago: Some(dec!(100_000_000)),
        shares_3y_ago: Some(dec!(75_000_000)),
        period_end_date: NaiveDate::from_ymd_opt(2026, 3, 31),
    };
    let merged = store.merge_xbrl_financials(vktx.id(), &snap, now).unwrap();
    assert_eq!(merged.cash_and_equivalents, Some(dec!(200_000_000)));
    assert_eq!(merged.marketable_securities, Some(dec!(600_000_000)));
    assert_eq!(merged.quarterly_operating_burn, Some(dec!(45_000_000)));
    // Overrides preserved intact:
    assert_eq!(merged.override_cash, Some(dec!(950_000_000)));
    assert_eq!(
        merged.stated_runway_note.as_deref(),
        Some("Guides into 2029")
    );
    assert_eq!(
        merged.shelf_atm_notes.as_deref(),
        Some("$500M S-3ASR shelf")
    );

    // ON DELETE CASCADE cleans up all 6B rows when asset is deleted
    store.delete_asset(vktx.id()).unwrap();
    assert!(
        store
            .get_asset_external_id(vktx.id(), PROVIDER_SEC_CIK)
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .list_sec_filings(vktx.id(), None, None)
            .unwrap()
            .is_empty()
    );
    assert!(store.get_biotech_financials(vktx.id()).unwrap().is_none());
}

#[test]
fn pipeline_trials_and_catalysts_crud_and_foreign_key_semantics() {
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, DatePrecision,
        DrugModality, DrugProgram, ProgramStage,
    };
    use crate::ids::{CatalystId, ClinicalTrialId, DrugProgramId};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let now = Utc::now();

    let prog = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vktx.id(),
        name: "VK2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: "GLP-1/GIP".into(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(5_000_000_000)),
        probability_of_success: Some(dec!(45)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.0)),
        source: "manual".into(),
        external_id: None,
        notes: "SubQ + Oral".into(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog).unwrap();
    assert_eq!(store.list_drug_programs(vktx.id()).unwrap().len(), 1);
    assert_eq!(
        store
            .list_all_drug_programs_grouped()
            .unwrap()
            .get(&vktx.id())
            .unwrap()
            .len(),
        1
    );

    let trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog.id),
        nct_id: "NCT06068946".into(),
        brief_title: "VENTURE Phase 2".into(),
        phase: "Phase 2".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK2735".into()],
        enrollment: Some(176),
        primary_completion_date: NaiveDate::from_ymd_opt(2026, 6, 30),
        primary_completion_precision: Some(DatePrecision::Month),
        completion_date: NaiveDate::from_ymd_opt(2026, 12, 31),
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "clinicaltrials_gov".into(),
        external_id: Some("NCT06068946".into()),
        last_synced_at: Some(now),
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_clinical_trial(&trial).unwrap();
    assert_eq!(
        store
            .count_clinical_trials_by_asset()
            .unwrap()
            .get(&vktx.id()),
        Some(&1)
    );

    // Duplicate (asset_id, nct_id) violates UNIQUE constraint
    let mut dup_trial = trial.clone();
    dup_trial.id = ClinicalTrialId::new();
    assert!(store.create_clinical_trial(&dup_trial).is_err());

    let cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog.id),
        trial_id: Some(trial.id),
        title: "VENTURE Oral Phase 2 Topline".into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Quarter,
        target_date: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
        date_label: "Q3 2026".into(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: "Primary endpoint weight loss at 13 weeks".into(),
        created_at: now,
        updated_at: now,
    };
    store.create_catalyst(&cat).unwrap();
    let (next_map, overdue_map) = store
        .list_next_upcoming_catalysts_by_asset(NaiveDate::from_ymd_opt(2026, 6, 1).unwrap())
        .unwrap();
    assert_eq!(next_map.get(&vktx.id()).unwrap().id, cat.id);
    assert_eq!(overdue_map.get(&vktx.id()).copied().unwrap_or(0), 0);

    // Past overdue catalyst does not shadow a future upcoming catalyst, and counts as overdue.
    let overdue_cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog.id),
        trial_id: Some(trial.id),
        title: "Past Q1 Readout".into(),
        catalyst_type: CatalystType::Phase1Readout,
        date_precision: DatePrecision::Exact,
        target_date: NaiveDate::from_ymd_opt(2026, 3, 15).unwrap(),
        date_label: "2026-03-15".into(),
        impact: CatalystImpact::High,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_catalyst(&overdue_cat).unwrap();
    let (next_map2, overdue_map2) = store
        .list_next_upcoming_catalysts_by_asset(NaiveDate::from_ymd_opt(2026, 6, 1).unwrap())
        .unwrap();
    assert_eq!(next_map2.get(&vktx.id()).unwrap().id, cat.id);
    assert_eq!(overdue_map2.get(&vktx.id()).copied(), Some(1));
    assert!(store.delete_catalyst(overdue_cat.id).unwrap());

    // Deleting a DrugProgram sets program_id = NULL on trials and catalysts without deleting them!
    assert!(store.delete_drug_program(prog.id).unwrap());
    let reloaded_trial = store.get_clinical_trial(trial.id).unwrap().unwrap();
    assert_eq!(reloaded_trial.program_id, None);
    let reloaded_cat = store.get_catalyst(cat.id).unwrap().unwrap();
    assert_eq!(reloaded_cat.program_id, None);
    assert_eq!(reloaded_cat.trial_id, Some(trial.id));

    // Deleting a ClinicalTrial sets trial_id = NULL on catalysts without deleting them!
    assert!(store.delete_clinical_trial(trial.id).unwrap());
    let reloaded_cat2 = store.get_catalyst(cat.id).unwrap().unwrap();
    assert_eq!(reloaded_cat2.trial_id, None);

    // Deleting the Asset cascades and removes remaining catalysts.
    store.delete_asset(vktx.id()).unwrap();
    assert!(store.list_asset_catalysts(vktx.id()).unwrap().is_empty());
}

#[test]
fn store_enforces_same_asset_links_and_sync_batch_preserves_user_fields() {
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, DatePrecision,
        DrugModality, DrugProgram, ProgramStage,
    };
    use crate::ids::{CatalystId, ClinicalTrialId, DrugProgramId};

    let store = Store::open_in_memory().unwrap();
    let asset_a = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let asset_b = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk",
        "NYSE",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset_a).unwrap();
    store.upsert_asset(&asset_b).unwrap();

    let now = Utc::now();
    let prog_a = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: asset_a.id(),
        name: "VK2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: String::new(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: None,
        probability_of_success: None,
        ownership_pct: None,
        peak_sales_multiple: None,
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog_a).unwrap();

    // Trial on asset_b cannot link to asset_a's program
    let bad_trial = ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: asset_b.id(),
        program_id: Some(prog_a.id),
        nct_id: "NCT06068946".into(),
        brief_title: "Cross-asset trial".into(),
        phase: "Phase 2".into(),
        overall_status: "RECRUITING".into(),
        conditions: vec![],
        interventions: vec![],
        enrollment: None,
        primary_completion_date: None,
        primary_completion_precision: None,
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: None,
        endpoint_hardness_override: None,
        source: "clinicaltrials_gov".into(),
        external_id: None,
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    assert!(store.create_clinical_trial(&bad_trial).is_err());

    // Valid trial on asset_a: user updates program_id and notes while a stale sync batch runs
    let mut trial_a = bad_trial.clone();
    trial_a.id = ClinicalTrialId::new();
    trial_a.asset_id = asset_a.id();
    trial_a.program_id = Some(prog_a.id);
    trial_a.notes = "User note".into();
    store.create_clinical_trial(&trial_a).unwrap();

    let mut stale_sync = trial_a.clone();
    stale_sync.program_id = None;
    stale_sync.notes = "Stale note".into();
    stale_sync.overall_status = "COMPLETED".into();

    let updated_ids = store.update_clinical_trials_batch(&[stale_sync]).unwrap();
    assert!(updated_ids.contains(&trial_a.id));

    let reloaded = store.get_clinical_trial(trial_a.id).unwrap().unwrap();
    assert_eq!(reloaded.overall_status, "COMPLETED");
    assert_eq!(reloaded.program_id, Some(prog_a.id));
    assert_eq!(reloaded.notes, "User note");

    // Cross-asset catalyst link rejected at Store layer too
    let bad_cat = Catalyst {
        id: CatalystId::new(),
        asset_id: asset_b.id(),
        program_id: Some(prog_a.id),
        trial_id: None,
        title: "Invalid link".into(),
        catalyst_type: CatalystType::Other,
        date_precision: DatePrecision::Year,
        target_date: NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        date_label: "2026".into(),
        impact: CatalystImpact::Medium,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    assert!(store.create_catalyst(&bad_cat).is_err());
}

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

#[test]
fn deleting_program_or_catalyst_clears_note_links_and_bulk_cache_lookup_works() {
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision, DrugModality,
        DrugProgram, NoteCategory, ProgramStage, ResearchNote,
    };
    use crate::ids::{CatalystId, DrugProgramId, ResearchNoteId};
    use crate::market_data::{AssetFundamentals, QuoteSummary};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    let nvo = Asset::new(
        Ticker::new("NVO"),
        "Novo Nordisk",
        "NYSE",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    store.upsert_asset(&nvo).unwrap();

    let now = Utc::now();
    let prog = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: vktx.id(),
        name: "VK2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: "GLP-1/GIP".into(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: Some(dec!(5_000_000_000)),
        probability_of_success: Some(dec!(40)),
        ownership_pct: Some(dec!(100)),
        peak_sales_multiple: Some(dec!(3.0)),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog).unwrap();

    let cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: Some(prog.id),
        trial_id: None,
        title: "Phase 2b readout".into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Quarter,
        target_date: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
        date_label: "Q3 2026".into(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_catalyst(&cat).unwrap();

    let note = ResearchNote {
        id: ResearchNoteId::new(),
        asset_id: vktx.id(),
        note_date: NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
        category: NoteCategory::TrialData,
        title: "Linked note".into(),
        body_md: "Should survive program/catalyst deletion".into(),
        filing_accession: None,
        program_id: Some(prog.id.to_string()),
        catalyst_id: Some(cat.id.to_string()),
        created_at: now,
        updated_at: now,
    };
    store.upsert_research_note(&note).unwrap();

    // Deleting program clears program_id without wiping note or catalyst_id
    assert!(store.delete_drug_program(prog.id).unwrap());
    let after_prog = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!(after_prog.len(), 1);
    assert_eq!(after_prog[0].program_id, None);
    assert_eq!(
        after_prog[0].catalyst_id.as_deref(),
        Some(cat.id.to_string().as_str())
    );

    // Deleting catalyst clears catalyst_id without wiping note
    assert!(store.delete_catalyst(cat.id).unwrap());
    let after_cat = store.list_research_notes(vktx.id(), None).unwrap();
    assert_eq!(after_cat.len(), 1);
    assert_eq!(after_cat[0].catalyst_id, None);

    // Bulk quote & fundamentals lookup matches stored entries (case-insensitive)
    store
        .upsert_cached_quote("VKTX", &QuoteSummary::from_price("VKTX", dec!(52.50), now))
        .unwrap();
    store
        .upsert_cached_quote("NVO", &QuoteSummary::from_price("NVO", dec!(120.00), now))
        .unwrap();
    store
        .upsert_cached_fundamentals(
            "VKTX",
            &AssetFundamentals {
                symbol: "VKTX".into(),
                as_of: now,
                market_cap: Some(5_500_000_000),
                ..AssetFundamentals::empty("VKTX", now)
            },
        )
        .unwrap();

    let syms = vec!["vktx".to_string(), "NVO".to_string(), "MISSING".to_string()];
    let quotes = store.list_cached_quotes_by_symbols(&syms).unwrap();
    assert_eq!(quotes.len(), 2);
    assert_eq!(quotes["VKTX"].price, dec!(52.50));
    assert_eq!(quotes["NVO"].price, dec!(120.00));

    let funds = store.list_cached_fundamentals_by_symbols(&syms).unwrap();
    assert_eq!(funds.len(), 1);
    assert_eq!(funds["VKTX"].market_cap, Some(5_500_000_000));
}

#[test]
fn phase_8a_v15_migration_persists_sec_items_and_catalyst_rubrics() {
    use crate::domain::alerts::AlertKind;
    use crate::domain::catalyst_rubric::{CatalystKillSwitchRubric, RubricRevision};
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision, FilingCategory,
        SecFiling,
    };
    use crate::ids::{CatalystId, CatalystRubricId, RubricRevisionId};

    let store = Store::open_in_memory().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "NASDAQ",
        "Viking",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();

    // v15 seeds operational_convergence alert policy
    let policies = store.list_alert_policies().unwrap();
    assert!(
        policies
            .iter()
            .any(|p| p.alert_kind == AlertKind::OperationalConvergence)
    );

    // sec_filings.items_json round-trip
    let f = SecFiling {
        asset_id: vktx.id(),
        accession_number: "0001607678-26-000777".into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: NaiveDate::from_ymd_opt(2026, 5, 10).unwrap(),
        report_date: None,
        primary_document: Some("f8k.htm".into()),
        description: Some("8-K".into()),
        sec_url: "https://www.sec.gov/example".into(),
        source: "sec_edgar".into(),
        items: vec!["5.02".into(), "1.02".into()],
    };
    store.upsert_sec_filings_batch(&[f]).unwrap();
    let loaded = store.list_sec_filings(vktx.id(), None, None).unwrap();
    assert_eq!(loaded[0].items, vec!["5.02", "1.02"]);

    // catalyst_rubrics + append-only catalyst_rubric_revisions
    let now = Utc::now();
    let cat = Catalyst {
        id: CatalystId::new(),
        asset_id: vktx.id(),
        program_id: None,
        trial_id: None,
        title: "Phase 3 topline".into(),
        catalyst_type: CatalystType::Phase3Readout,
        date_precision: DatePrecision::Exact,
        target_date: NaiveDate::from_ymd_opt(2026, 9, 1).unwrap(),
        date_label: "2026-09-01".into(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    store.create_catalyst(&cat).unwrap();

    let rubric = CatalystKillSwitchRubric {
        id: CatalystRubricId::new(),
        catalyst_id: cat.id,
        asset_id: vktx.id(),
        program_id: None,
        trial_id: None,
        min_delta_pp: Some(dec!(12.5)),
        max_hr: Some(dec!(0.75)),
        max_p_value: Some(dec!(0.05)),
        require_itt: true,
        max_sae_rate_pct: Some(dec!(10)),
        max_ae_discontinuation_pct: Some(dec!(12)),
        max_dropout_imbalance_pp: Some(dec!(8)),
        action_on_hit: "Add".into(),
        action_on_mixed: "Hold".into(),
        action_on_kill: "Exit".into(),
        locked_manual_pos_pct: Some(dec!(45)),
        locked_evidence_pos_pct: Some(dec!(42.5)),
        notes: "Pre-registered".into(),
        locked_at: now,
        created_at: now,
        updated_at: now,
    };
    store.insert_catalyst_rubric(&rubric).unwrap();
    let fetched = store
        .get_catalyst_rubric_by_catalyst(cat.id)
        .unwrap()
        .expect("rubric exists");
    assert_eq!(fetched.max_hr, Some(dec!(0.75)));
    assert_eq!(fetched.locked_evidence_pos_pct, Some(dec!(42.5)));

    let rev = RubricRevision {
        id: RubricRevisionId::new(),
        rubric_id: rubric.id,
        catalyst_id: cat.id,
        changed_at: now,
        summary: "max_hr: 0.75 -> 0.85 (softened)".into(),
        softened_threshold: true,
        days_before_catalyst: Some(14),
        post_readout: false,
        diff_json: "[]".into(),
    };
    store.insert_rubric_revision(&rev).unwrap();
    let revs = store.list_rubric_revisions(rubric.id).unwrap();
    assert_eq!(revs.len(), 1);
    assert!(revs[0].softened_threshold);
}

#[test]
fn phase_8b_v16_migration_idempotency_and_protocol_safety_storage() {
    use crate::domain::clinical_evidence::ReadoutArmResult;
    use crate::domain::protocol_forensics::ProtocolCrossExamResult;
    use crate::domain::research::{
        ClinicalTrial, DrugModality, DrugProgram, ProgramStage, TrialProtocolDetails,
    };
    use crate::domain::safety_forensics::{
        ArmSafetySlice, CuratedControlBenchmark, TrialSafetyProfile,
    };
    use crate::domain::target_biology::{
        BiologicalTarget, GeneticDirectionality, TargetBiologyProfile,
    };
    use crate::engine::protocol_forensics::cross_examine_protocols;
    use crate::ids::{BiologicalTargetId, ClinicalTrialId, ControlBenchmarkId, DrugProgramId};

    let store = Store::open_in_memory().unwrap();
    // Re-running migrate on a v16 DB must be cleanly idempotent
    super::migrations::migrate(&store.conn).unwrap();
    let version: i64 = store
        .conn
        .query_row("PRAGMA user_version;", [], |row| row.get(0))
        .unwrap();
    assert!(version >= 16);

    let now = Utc::now();
    let asset = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset).unwrap();

    // Directionality round-trip on BiologicalTarget
    let target = BiologicalTarget {
        id: BiologicalTargetId::new(),
        hgnc_symbol: "GLP1R".into(),
        name: "GLP-1 Receptor".into(),
        ensembl_id: Some("ENSG00000112164".into()),
        uniprot_id: None,
        biotype: None,
        pathway: Some("Incretin".into()),
        biology_summary: String::new(),
        directionality_verified: Some(GeneticDirectionality::LossOfFunctionProtect),
        open_targets_profile: None,
        synced_at: None,
        created_at: now,
        updated_at: now,
    };
    store.create_biological_target(&target).unwrap();
    let loaded_target = store.get_biological_target(target.id).unwrap().unwrap();
    assert_eq!(
        loaded_target.directionality_verified,
        Some(GeneticDirectionality::LossOfFunctionProtect)
    );
    assert!(
        store
            .update_biological_target_directionality(
                target.id,
                Some(GeneticDirectionality::GainOfFunctionInhibit),
                now
            )
            .unwrap()
    );
    assert_eq!(
        store
            .get_biological_target(target.id)
            .unwrap()
            .unwrap()
            .directionality_verified,
        Some(GeneticDirectionality::GainOfFunctionInhibit)
    );

    // Program + two trials -> protocol_comparisons + trial_safety_profiles + curated_control_benchmarks
    let prog = DrugProgram {
        id: DrugProgramId::new(),
        asset_id: asset.id(),
        name: "VK-2735".into(),
        modality: DrugModality::Peptide,
        mechanism_of_action: "GLP-1/GIP agonist".into(),
        indication: "Obesity".into(),
        therapeutic_area: None,
        stage: ProgramStage::Phase2,
        is_lead: true,
        partner_name: None,
        peak_sales_usd: None,
        probability_of_success: None,
        ownership_pct: None,
        peak_sales_multiple: None,
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        position: 0,
        created_at: now,
        updated_at: now,
    };
    store.create_drug_program(&prog).unwrap();

    let mk_trial = |nct: &str, phase: &str, n: i64| ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id: asset.id(),
        program_id: Some(prog.id),
        nct_id: nct.into(),
        brief_title: format!("Trial {nct}"),
        phase: phase.into(),
        overall_status: "RECRUITING".into(),
        conditions: vec!["Obesity".into()],
        interventions: vec!["VK-2735".into()],
        enrollment: Some(n),
        primary_completion_date: None,
        primary_completion_precision: None,
        completion_date: None,
        prev_status: None,
        prev_primary_completion_date: None,
        protocol: Some(TrialProtocolDetails::default()),
        endpoint_hardness_override: None,
        source: "manual".into(),
        external_id: None,
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    };
    let t_early = mk_trial("NCT06000001", "Phase 2", 45);
    let t_piv = mk_trial("NCT06000002", "Phase 3", 400);
    store.create_clinical_trial(&t_early).unwrap();
    store.create_clinical_trial(&t_piv).unwrap();

    let cmp = cross_examine_protocols(&t_early, &t_piv, now);
    let cmp_id = store.insert_protocol_comparison(&cmp).unwrap();
    let cmps: Vec<ProtocolCrossExamResult> =
        store.list_protocol_comparisons_for_trial(t_piv.id).unwrap();
    assert_eq!(cmps.len(), 1);
    assert_eq!(cmps[0].id, Some(cmp_id));
    assert!(store.delete_protocol_comparison(cmp_id).unwrap());

    let safety = TrialSafetyProfile {
        trial_id: t_early.id,
        nct_id: t_early.nct_id.clone(),
        arms: vec![ArmSafetySlice {
            arm_name: "VK-2735 15 mg".into(),
            started_n: Some(60),
            sae_rate_pct: Some(dec!(3.3)),
            ..Default::default()
        }],
        sae_terms: vec!["Nausea".into()],
        source: "ctgov_results".into(),
        fetched_at: now,
    };
    store.upsert_trial_safety_profile(&safety).unwrap();
    let loaded_safety = store.get_trial_safety_profile(t_early.id).unwrap().unwrap();
    assert_eq!(loaded_safety.arms[0].sae_rate_pct, Some(dec!(3.3)));

    let bench = CuratedControlBenchmark {
        id: ControlBenchmarkId::new(),
        program_id: prog.id,
        label: "SURMOUNT Placebo".into(),
        source_citation: "NEJM 2022".into(),
        endpoint_name: "Body Weight Change %".into(),
        timepoint_weeks: Some(dec!(72)),
        line_of_therapy: "1L".into(),
        control_rate_or_mean: dec!(-3.1),
        control_sd: Some(dec!(4.5)),
        control_n: 643,
        is_binary_rate: false,
        higher_is_better: false,
        created_at: now,
    };
    store.insert_curated_control_benchmark(&bench).unwrap();
    let benches = store.list_curated_control_benchmarks(prog.id).unwrap();
    assert_eq!(benches.len(), 1);
    assert_eq!(benches[0].control_rate_or_mean, dec!(-3.1));
    assert!(
        store
            .delete_curated_control_benchmark(prog.id, bench.id)
            .unwrap()
    );
    assert!(
        store
            .list_curated_control_benchmarks(prog.id)
            .unwrap()
            .is_empty()
    );

    // Backwards-compat JSON deserialization for pre-Phase-8B cached payloads lacking new fields
    let legacy_profile_json = r#"{
        "ensembl_id": "ENSG00000133703",
        "approved_symbol": "KRAS",
        "approved_name": "KRAS",
        "fetched_at": "2026-01-01T00:00:00Z"
    }"#;
    let legacy_prof: TargetBiologyProfile = serde_json::from_str(legacy_profile_json).unwrap();
    assert!(legacy_prof.subcellular_locations.is_empty());
    assert!(legacy_prof.genetic_constraint.is_none());
    assert!(legacy_prof.depmap_essentiality.is_empty());
    assert!(legacy_prof.interactions.is_empty());
    assert!(legacy_prof.known_drugs.is_empty());

    let legacy_target_json = format!(
        r#"{{
            "id": "{}",
            "hgnc_symbol": "KRAS",
            "name": "KRAS",
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z"
        }}"#,
        BiologicalTargetId::new()
    );
    let legacy_target: BiologicalTarget = serde_json::from_str(&legacy_target_json).unwrap();
    assert!(legacy_target.directionality_verified.is_none());

    let legacy_proto: TrialProtocolDetails =
        serde_json::from_str(r#"{"sponsor": "Acme Bio", "has_results": false}"#).unwrap();
    assert!(legacy_proto.has_dmc.is_none());
    assert!(legacy_proto.us_eu_site_share_pct.is_none());
    assert!(legacy_proto.intervention_descriptions.is_empty());

    let legacy_arm: ReadoutArmResult =
        serde_json::from_str(r#"{"arm_name": "Active", "response_rate_pct": "42.5"}"#).unwrap();
    assert!(legacy_arm.ae_dropout_n.is_none());
    assert!(legacy_arm.baseline_age_mean.is_none());
}

#[test]
fn sec_filing_documents_round_trip_and_cleanup() {
    use crate::domain::research::{FilingCategory, SecFiling, SecFilingDocument};

    let store = store();
    let asset = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&asset).unwrap();

    let filing = SecFiling {
        asset_id: asset.id(),
        accession_number: "0001564590-26-009999".into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        report_date: None,
        primary_document: Some("vktx-8k.htm".into()),
        description: Some("Current Report".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/vktx-8k.htm"
            .into(),
        source: "sec_edgar".into(),
        items: vec!["7.01".into(), "8.01".into()],
    };
    assert_eq!(store.upsert_sec_filings_batch(&[filing]).unwrap(), 1);

    let now = Utc::now();
    let docs = vec![
        SecFilingDocument {
            asset_id: asset.id(),
            accession_number: "0001564590-26-009999".into(),
            doc_role: "primary".into(),
            doc_type: "8-K".into(),
            filename: "vktx-8k.htm".into(),
            description: Some("8-K Body".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/vktx-8k.htm"
                    .into(),
            plain_text: "Item 7.01 Regulation FD Disclosure".into(),
            char_count: 34,
            excerpt: "Item 7.01 Regulation FD Disclosure".into(),
            fetched_at: now,
        },
        SecFilingDocument {
            asset_id: asset.id(),
            accession_number: "0001564590-26-009999".into(),
            doc_role: "ex99_1".into(),
            doc_type: "EX-99.1".into(),
            filename: "ex99-1.htm".into(),
            description: Some("Press Release".into()),
            sec_url:
                "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/ex99-1.htm"
                    .into(),
            plain_text: "VKTX Phase 2b topline results p < 0.0001".into(),
            char_count: 40,
            excerpt: "VKTX Phase 2b topline results".into(),
            fetched_at: now,
        },
    ];

    assert_eq!(store.upsert_sec_filing_documents_batch(&docs).unwrap(), 2);
    // Upserting same roles updates in place with 0 new inserts
    assert_eq!(store.upsert_sec_filing_documents_batch(&docs).unwrap(), 0);

    let metas = store.list_sec_filing_document_metas(asset.id()).unwrap();
    assert_eq!(metas.len(), 2);
    assert_eq!(
        metas[0].filing_date,
        Some(NaiveDate::from_ymd_opt(2026, 12, 10).unwrap())
    );
    assert_eq!(metas[0].form_type.as_deref(), Some("8-K"));

    let for_acc = store
        .list_sec_filing_documents_for_accession(asset.id(), "0001564590-26-009999")
        .unwrap();
    assert_eq!(for_acc.len(), 2);
    // Ordered ex99_1 before primary
    assert_eq!(for_acc[0].doc_role, "ex99_1");
    assert_eq!(for_acc[1].doc_role, "primary");

    let cached_acc = store.cached_sec_document_accessions(asset.id()).unwrap();
    assert!(cached_acc.contains("0001564590-26-009999"));

    let for_asset = store
        .list_sec_filing_documents_for_asset(asset.id(), Some(10))
        .unwrap();
    assert_eq!(for_asset.len(), 2);

    assert_eq!(store.delete_sec_filings_for_asset(asset.id()).unwrap(), 1);
    assert!(
        store
            .list_sec_filing_document_metas(asset.id())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn scorecard_overrides_round_trip_and_delete() {
    use crate::domain::scorecard::{RuleStatus, ScorecardRuleKey, ScorecardRuleOverride};

    let store = store();
    let asset = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&asset).unwrap();

    let now = Utc::now();
    let ov = ScorecardRuleOverride {
        asset_id: asset.id(),
        rule_key: ScorecardRuleKey::Rule2AcquirerValue,
        status_override: Some(RuleStatus::Pass),
        rationale: "Obesity bolt-on".into(),
        named_competitors: None,
        cross_moa_note: None,
        acquirer_fit_note: Some("LLY / NVO".into()),
        competing_p23_trial_count: None,
        updated_at: now,
    };
    store.upsert_scorecard_override(&ov).unwrap();

    let map = store.list_scorecard_overrides(asset.id()).unwrap();
    assert_eq!(map.len(), 1);
    assert_eq!(
        map[&ScorecardRuleKey::Rule2AcquirerValue].status_override,
        Some(RuleStatus::Pass)
    );
    assert_eq!(
        store.list_all_scorecard_overrides_grouped().unwrap().len(),
        1
    );
    assert!(
        store
            .delete_scorecard_override(asset.id(), ScorecardRuleKey::Rule2AcquirerValue)
            .unwrap()
    );
    assert!(
        store
            .list_scorecard_overrides(asset.id())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn discovery_state_13dg_and_trial_inflections_round_trip() {
    use crate::domain::discovery::{
        Discovery13dgFiling, DiscoveryCandidateState, DiscoveryStateKind, DiscoveryTrialInflection,
        TrialInflectionKind,
    };
    use crate::domain::funds::{FundCategory, TrackedFund};
    use crate::ids::TrackedFundId;

    let store = store();
    let now = Utc::now();
    let fund = match store.get_tracked_fund_by_cik("0001346824").unwrap() {
        Some(existing) => existing,
        None => {
            let f = TrackedFund {
                id: TrackedFundId::new(),
                cik: "0001346824".into(),
                name: "RA Capital Management LP".into(),
                short_name: "RA Capital".into(),
                category: FundCategory::BiotechSpecialist,
                enabled: true,
                created_at: now,
            };
            store.create_tracked_fund(&f).unwrap();
            f
        }
    };

    // Candidate state
    let state = DiscoveryCandidateState {
        candidate_key: "ticker:GPCR".into(),
        ticker: Some("GPCR".into()),
        state: DiscoveryStateKind::Snoozed,
        snooze_until: Some(NaiveDate::from_ymd_opt(2027, 1, 15).unwrap()),
        reason: "Waiting for Phase 2b start".into(),
        updated_at: now,
    };
    store.upsert_discovery_candidate_state(&state).unwrap();
    let states = store.list_discovery_candidate_states().unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].candidate_key, "ticker:GPCR");
    assert_eq!(
        states[0].snooze_until,
        Some(NaiveDate::from_ymd_opt(2027, 1, 15).unwrap())
    );

    // 13D/13G filings cache
    let f = Discovery13dgFiling {
        accession_number: "0001346824-26-000123".into(),
        fund_id: fund.id,
        fund_short_name: fund.short_name.clone(),
        form_type: "SC 13G".into(),
        filing_date: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
        subject_company: "Structure Therapeutics Inc.".into(),
        cusip: Some("86366E106".into()),
        ticker: Some("GPCR".into()),
        ownership_pct: Some(dec!(7.4)),
        is_activist: false,
        sec_url: "https://www.sec.gov/Archives/edgar/data/1346824/example.htm".into(),
        fetched_at: now,
    };
    assert_eq!(store.upsert_discovery_13dg_batch(&[f]).unwrap(), 1);
    assert!(
        store
            .cached_discovery_13dg_accessions(fund.id)
            .unwrap()
            .contains("0001346824-26-000123")
    );
    assert_eq!(
        store
            .list_discovery_13dg_filings(Some(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()))
            .unwrap()
            .len(),
        1
    );

    // Trial inflections cache
    let inf = DiscoveryTrialInflection {
        nct_id: "NCT06412345".into(),
        brief_title: "ORIGIN-3 Phase 3 Atacicept".into(),
        sponsor_name: "Vera Therapeutics".into(),
        ticker: Some("VERA".into()),
        phase: "PHASE3".into(),
        overall_status: "ACTIVE_NOT_RECRUITING".into(),
        inflection_kind: TrialInflectionKind::PivotalWindow3To12m,
        conditions: vec!["IgAN".into()],
        interventions: vec!["atacicept".into()],
        enrollment: Some(250),
        start_date: Some(NaiveDate::from_ymd_opt(2025, 3, 1).unwrap()),
        primary_completion_date: Some(NaiveDate::from_ymd_opt(2027, 6, 15).unwrap()),
        allocation: Some("RANDOMIZED".into()),
        fetched_at: now,
    };
    assert_eq!(
        store.replace_discovery_trial_inflections(&[inf]).unwrap(),
        1
    );
    let trials = store.list_discovery_trial_inflections().unwrap();
    assert_eq!(trials.len(), 1);
    assert_eq!(trials[0].nct_id, "NCT06412345");

    assert!(
        store
            .delete_discovery_candidate_state("ticker:GPCR")
            .unwrap()
    );
    assert!(store.list_discovery_candidate_states().unwrap().is_empty());
}
