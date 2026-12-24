use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::State;
use chrono::{NaiveDate, Utc};
use serde::Serialize;

use super::{ApiError, AppState};
use crate::app::storage::CatalystFilter;
use crate::domain::funds::FundCategory;
use crate::domain::research::{
    CatalystImpact, CatalystOutcome, CatalystType, DatePrecision, ProgramStage,
};
use crate::engine::research::compute_pipeline_valuation;
use crate::ids::{AssetId, CatalystId, DrugProgramId, TrackedFundId};
use crate::market_data::{MarketDataProvider, QuoteSummary};

const MAX_PALETTE_CATALYSTS: usize = 300;

#[derive(Serialize)]
pub(super) struct PaletteAssetEntry {
    pub asset_id: AssetId,
    pub is_held: bool,
    pub is_watchlisted: bool,
    pub has_biotech: bool,
    pub lead_stage: Option<ProgramStage>,
    pub next_catalyst_type: Option<CatalystType>,
    pub next_catalyst_title: Option<String>,
    pub next_catalyst_date: Option<NaiveDate>,
    pub program_names: Vec<String>,
    pub trial_nct_ids: Vec<String>,
    pub cached_quote: Option<QuoteSummary>,
}

#[derive(Serialize)]
pub(super) struct PaletteCatalystEntry {
    pub id: CatalystId,
    pub asset_id: AssetId,
    pub symbol: String,
    pub asset_name: String,
    pub title: String,
    pub catalyst_type: CatalystType,
    pub date_precision: DatePrecision,
    pub target_date: NaiveDate,
    pub date_label: String,
    pub impact: CatalystImpact,
    pub program_name: Option<String>,
    pub trial_nct_id: Option<String>,
    pub is_held: bool,
    pub is_watchlisted: bool,
    pub days_until: i64,
}

#[derive(Serialize)]
pub(super) struct PaletteFundEntry {
    pub id: TrackedFundId,
    pub name: String,
    pub short_name: String,
    pub cik: String,
    pub category: FundCategory,
    pub enabled: bool,
}

#[derive(Serialize)]
pub(super) struct CommandPaletteIndex {
    pub assets: Vec<PaletteAssetEntry>,
    pub catalysts: Vec<PaletteCatalystEntry>,
    pub funds: Vec<PaletteFundEntry>,
    pub unread_alerts: usize,
}

pub(super) async fn get_command_palette<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<CommandPaletteIndex>, ApiError> {
    let today = Utc::now().date_naive();
    let store = state.lock_store()?;
    let held_ids = store.list_held_asset_ids()?;
    let watchlisted_ids = store.list_all_watchlisted_asset_ids()?;
    let assets_vec = store.list_assets()?;
    let mut programs_map = store.list_all_drug_programs_grouped()?;
    let mut trial_ncts_by_asset = store.list_trial_ncts_by_asset()?;
    let trial_ncts_by_id = store.list_all_trial_ncts()?;
    let upcoming_catalysts = store.list_catalysts(&CatalystFilter {
        outcome: Some(CatalystOutcome::Upcoming),
        ..Default::default()
    })?;

    let mut next_cat_idx = HashMap::new();
    let mut biotech_cat_assets = HashSet::new();
    for (idx, cat) in upcoming_catalysts.iter().enumerate() {
        next_cat_idx.entry(cat.asset_id).or_insert(idx);
        if matches!(
            cat.catalyst_type,
            CatalystType::Pdufa
                | CatalystType::AdCom
                | CatalystType::Phase1Readout
                | CatalystType::Phase2Readout
                | CatalystType::Phase3Readout
                | CatalystType::IndFiling
                | CatalystType::NdaBlaFiling
        ) {
            biotech_cat_assets.insert(cat.asset_id);
        }
    }

    let symbols: Vec<_> = assets_vec
        .iter()
        .map(|a| a.market_symbol().trim().to_ascii_uppercase())
        .collect();
    let quote_map = store.list_cached_quotes_by_symbols(&symbols)?;
    let program_names_by_id: HashMap<DrugProgramId, String> = programs_map
        .values()
        .flatten()
        .map(|p| (p.id, p.name.clone()))
        .collect();

    let mut asset_lookup = HashMap::with_capacity(assets_vec.len());
    let mut assets = Vec::with_capacity(assets_vec.len());
    for asset in assets_vec {
        let id = asset.id();
        let sym = asset.market_symbol().to_string();
        let sym_key = sym.trim().to_ascii_uppercase();
        asset_lookup.insert(id, (sym, asset.name().to_string()));
        let progs = programs_map.remove(&id).unwrap_or_default();
        let trial_nct_ids = trial_ncts_by_asset.remove(&id).unwrap_or_default();
        let next_cat = next_cat_idx.get(&id).map(|&i| &upcoming_catalysts[i]);
        let has_biotech =
            !progs.is_empty() || !trial_nct_ids.is_empty() || biotech_cat_assets.contains(&id);
        let lead_stage = (!progs.is_empty())
            .then(|| compute_pipeline_valuation(&progs, None).lead_stage)
            .flatten();
        assets.push(PaletteAssetEntry {
            asset_id: id,
            is_held: held_ids.contains(&id),
            is_watchlisted: watchlisted_ids.contains(&id),
            has_biotech,
            lead_stage,
            next_catalyst_type: next_cat.as_ref().map(|c| c.catalyst_type),
            next_catalyst_title: next_cat.as_ref().map(|c| c.title.clone()),
            next_catalyst_date: next_cat.as_ref().map(|c| c.target_date),
            program_names: progs.into_iter().map(|p| p.name).collect(),
            trial_nct_ids,
            cached_quote: quote_map.get(&sym_key).cloned(),
        });
    }

    let catalysts = upcoming_catalysts
        .into_iter()
        .filter_map(|cat| {
            let (symbol, asset_name) = asset_lookup.get(&cat.asset_id)?;
            let program_name = cat
                .program_id
                .and_then(|pid| program_names_by_id.get(&pid).cloned());
            let trial_nct_id = cat
                .trial_id
                .and_then(|tid| trial_ncts_by_id.get(&tid).cloned());
            let days_until = (cat.target_date - today).num_days();
            Some(PaletteCatalystEntry {
                id: cat.id,
                asset_id: cat.asset_id,
                symbol: symbol.clone(),
                asset_name: asset_name.clone(),
                title: cat.title,
                catalyst_type: cat.catalyst_type,
                date_precision: cat.date_precision,
                target_date: cat.target_date,
                date_label: cat.date_label,
                impact: cat.impact,
                program_name,
                trial_nct_id,
                is_held: held_ids.contains(&cat.asset_id),
                is_watchlisted: watchlisted_ids.contains(&cat.asset_id),
                days_until,
            })
        })
        .take(MAX_PALETTE_CATALYSTS)
        .collect();

    let funds = store
        .list_tracked_funds()?
        .into_iter()
        .map(|f| PaletteFundEntry {
            id: f.id,
            name: f.name,
            short_name: f.short_name,
            cik: f.cik,
            category: f.category,
            enabled: f.enabled,
        })
        .collect();
    let unread_alerts = store.count_unread_alerts()?;
    Ok(Json(CommandPaletteIndex {
        assets,
        catalysts,
        funds,
        unread_alerts,
    }))
}
