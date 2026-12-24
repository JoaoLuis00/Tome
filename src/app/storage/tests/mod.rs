use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, CatalystType, ClinicalTrial, DatePrecision,
    DrugModality, DrugProgram, ProgramStage,
};
use crate::ids::{AssetId, CatalystId, ClinicalTrialId, DrugProgramId};
use chrono::{NaiveDate, Utc};

use super::{Store, migrations};

mod forensics_and_rubrics;
mod funds;
mod pipeline;
mod portfolio_and_cache;
mod research_and_filings;
mod scorecard_and_discovery;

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

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

fn mk_prog(
    asset_id: AssetId,
    name: &str,
    modality: DrugModality,
    moa: &str,
    ind: &str,
) -> DrugProgram {
    let now = Utc::now();
    DrugProgram {
        id: DrugProgramId::new(),
        asset_id,
        name: name.into(),
        modality,
        mechanism_of_action: moa.into(),
        indication: ind.into(),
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
    }
}

fn mk_trial(
    asset_id: AssetId,
    program_id: Option<DrugProgramId>,
    nct: &str,
    title: &str,
) -> ClinicalTrial {
    let now = Utc::now();
    ClinicalTrial {
        id: ClinicalTrialId::new(),
        asset_id,
        program_id,
        nct_id: nct.into(),
        brief_title: title.into(),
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
        source: "manual".into(),
        external_id: None,
        last_synced_at: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    }
}

fn mk_cat(
    asset_id: AssetId,
    program_id: Option<DrugProgramId>,
    trial_id: Option<ClinicalTrialId>,
    title: &str,
    date: NaiveDate,
    label: &str,
) -> Catalyst {
    let now = Utc::now();
    Catalyst {
        id: CatalystId::new(),
        asset_id,
        program_id,
        trial_id,
        title: title.into(),
        catalyst_type: CatalystType::Phase2Readout,
        date_precision: DatePrecision::Quarter,
        target_date: date,
        date_label: label.into(),
        impact: CatalystImpact::Binary,
        outcome: CatalystOutcome::Upcoming,
        outcome_notes: String::new(),
        source: "manual".into(),
        external_id: None,
        notes: String::new(),
        created_at: now,
        updated_at: now,
    }
}
