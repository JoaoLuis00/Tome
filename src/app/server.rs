//! Axum HTTP JSON API server (`tome serve`).
//!
//! Exposes portfolios, assets (including Yahoo Finance search/lookup),
//! transactions, holdings, and live/cached multi-currency snapshots over REST.
//! All monetary values are serialized as decimal strings to preserve exact
//! `rust_decimal` precision for web and native clients.

macro_rules! eval_saved_handlers {
    (
        resp: $resp:ident,
        key: $key_field:ident,
        upper_key: $upper:expr,
        out: $out_field:ident,
        input: $input:ty,
        output: $output:ty,
        get_fn: $get_fn:ident,
        put_fn: $put_fn:ident,
        store_get: $store_get:ident,
        store_put: $store_put:ident,
        eval: $eval:path $(,)?
    ) => {
        #[derive(Debug, Serialize)]
        struct $resp {
            $key_field: String,
            input: Option<$input>,
            $out_field: Option<$output>,
            updated_at: Option<DateTime<Utc>>,
        }

        async fn $get_fn<P: MarketDataProvider>(
            State(state): State<AppState<P>>,
            Path(raw_key): Path<String>,
        ) -> Result<Json<$resp>, ApiError> {
            let key = if $upper {
                raw_key.trim().to_ascii_uppercase()
            } else {
                raw_key
            };
            let saved = state.with_store(|store| Ok(store.$store_get(&key)?))?;
            Ok(match saved {
                None => Json($resp {
                    $key_field: key,
                    input: None,
                    $out_field: None,
                    updated_at: None,
                }),
                Some(saved) => {
                    let evaluated = $eval(&saved.input);
                    Json($resp {
                        $key_field: saved.$key_field,
                        input: Some(saved.input),
                        $out_field: Some(evaluated),
                        updated_at: Some(saved.updated_at),
                    })
                }
            })
        }

        async fn $put_fn<P: MarketDataProvider>(
            State(state): State<AppState<P>>,
            Path(key): Path<String>,
            Json(input): Json<$input>,
        ) -> Result<Json<$resp>, ApiError> {
            let evaluated = $eval(&input);
            let saved = state.with_store(|store| Ok(store.$store_put(&key, &input)?))?;
            Ok(Json($resp {
                $key_field: saved.$key_field,
                input: Some(saved.input),
                $out_field: Some(evaluated),
                updated_at: Some(saved.updated_at),
            }))
        }
    };
}

mod alerts;
mod assets;
mod asymmetric_alpha;
mod catalyst_sizing;
mod causal_synthesis;
mod clinical_evidence;
mod command_palette;
mod discovery;
mod filings;
mod forensics;
mod funds;
pub(crate) mod ipo;
mod market;
pub(crate) mod market_calendar;
mod moa_exposure;
mod moa_radar;
mod performance;
mod pipeline;
mod portfolios;
mod protocol_forensics;
mod quant_forensics;
mod research;
mod scorecard;
mod snapshot;
mod target_biology;
#[cfg(test)]
pub(super) mod test_support;
#[cfg(test)]
mod tests;
pub(crate) mod ticker_resolution;
mod transactions;
mod translational_modality;
mod watchlist;

pub(crate) use catalyst_sizing::build_asset_catalyst_risk;
pub(crate) use causal_synthesis::{
    build_offline_calibration_scorecard, build_offline_program_conviction_tree,
    build_offline_program_pk_pd,
};
pub(crate) use clinical_evidence::assemble_asset_program_evidence;
pub(crate) use discovery::{
    DiscoveryRadarQueryOptions, build_discovery_radar_from_store, parse_discovery_window_days,
};
pub(crate) use filings::{
    compute_asset_runway_from_store, extract_cik_info, resolve_sec_user_agent,
    select_material_uncached_filings, sync_asset_filings_inner,
};
pub(crate) use forensics::build_asset_forensics;
pub(crate) use funds::{load_latest_fund_quarters, sync_fund_inner};
pub(crate) use ipo::IpoContext;
pub(crate) use moa_exposure::build_portfolio_moa_exposure;
pub(crate) use moa_radar::build_offline_targets_radar;
pub(crate) use pipeline::load_cached_usd_fx_rates;
pub(crate) use protocol_forensics::build_offline_trial_safety_forensics;
pub(crate) use scorecard::build_asset_scorecard;
pub(crate) use ticker_resolution::{NameTickerLookup, ensure_sec_company_directory_fresh};

use std::collections::HashSet;
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use chrono::Duration;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tower_http::cors::{Any, CorsLayer};

mod web_assets {
    include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));
}

use crate::app::notifier::Notifier;
use crate::app::poller::spawn_background_poller;
use crate::app::research_providers::{
    ClinicalTrialsGovProvider, EbiChEmblProvider, EuropePmcProvider, GtexHpaProvider,
    OpenFdaApiProvider, OpenTargetsProvider, ReactomePathwayProvider, RssPressReleaseProvider,
    Sec13fProvider, SecEdgarProvider,
};
use crate::app::storage::{StorageError, Store};
use crate::domain::asset::Asset;
use crate::domain::portfolio::Portfolio;
use crate::errors::{AssetError, EngineError, Error, MarketDataError, TransactionError};
use crate::ids::{AssetId, PortfolioId, TrackedFundId};
use crate::market_data::MarketDataProvider;
use crate::research_data::{
    AnalystRatingsProvider, ChEmblProvider, ClinicalTrialsProvider, FilingsProvider,
    InstitutionalHoldingsProvider, LiteratureProvider, NoopAnalystRatingsProvider,
    NoopChEmblProvider, NoopClinicalTrialsProvider, NoopFilingsProvider,
    NoopInstitutionalHoldingsProvider, NoopLiteratureProvider, NoopOpenFdaProvider,
    NoopPathwayInteractionProvider, NoopPressReleaseProvider, NoopTargetBiologyProvider,
    NoopTissueExpressionProvider, NoopXbrlFinancialsProvider, OpenFdaProvider,
    PathwayInteractionProvider, PressReleaseProvider, ResearchDataError, TargetBiologyProvider,
    TissueExpressionProvider, XbrlFinancialsProvider,
};

/// Non-generic container of swappable research providers (avoids generic bloat
/// on `AppState` as 6A–7B providers plug in).
#[derive(Clone)]
pub struct ResearchServices {
    pub analyst_ratings: Arc<dyn AnalystRatingsProvider>,
    pub filings: Arc<dyn FilingsProvider>,
    pub xbrl: Arc<dyn XbrlFinancialsProvider>,
    pub clinical_trials: Arc<dyn ClinicalTrialsProvider>,
    pub institutional_holdings: Arc<dyn InstitutionalHoldingsProvider>,
    pub press_releases: Arc<dyn PressReleaseProvider>,
    pub target_biology: Arc<dyn TargetBiologyProvider>,
    pub literature: Arc<dyn LiteratureProvider>,
    pub open_fda: Arc<dyn OpenFdaProvider>,
    pub chembl: Arc<dyn ChEmblProvider>,
    pub tissue_expression: Arc<dyn TissueExpressionProvider>,
    pub pathway_provider: Arc<dyn PathwayInteractionProvider>,
}

impl Default for ResearchServices {
    fn default() -> Self {
        Self {
            analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
            filings: Arc::new(NoopFilingsProvider),
            xbrl: Arc::new(NoopXbrlFinancialsProvider),
            clinical_trials: Arc::new(NoopClinicalTrialsProvider),
            institutional_holdings: Arc::new(NoopInstitutionalHoldingsProvider),
            press_releases: Arc::new(NoopPressReleaseProvider),
            target_biology: Arc::new(NoopTargetBiologyProvider),
            literature: Arc::new(NoopLiteratureProvider),
            open_fda: Arc::new(NoopOpenFdaProvider),
            chembl: Arc::new(NoopChEmblProvider),
            tissue_expression: Arc::new(NoopTissueExpressionProvider),
            pathway_provider: Arc::new(NoopPathwayInteractionProvider),
        }
    }
}

impl ResearchServices {
    /// Constructs the default free live providers (`SecEdgarProvider` sharing one
    /// rate limiter and CIK ticker cache across filings, XBRL, and 13F calls, plus
    /// `ClinicalTrialsGovProvider`, `RssPressReleaseProvider`, `OpenTargetsProvider`,
    /// `EuropePmcProvider`, `OpenFdaApiProvider`, `EbiChEmblProvider`,
    /// `GtexHpaProvider`, and `ReactomePathwayProvider`).
    pub fn live() -> Self {
        let sec = Arc::new(SecEdgarProvider::new());
        let sec_13f = Arc::new(Sec13fProvider::new(Arc::clone(&sec)));
        Self {
            analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
            filings: Arc::clone(&sec) as Arc<dyn FilingsProvider>,
            xbrl: sec as Arc<dyn XbrlFinancialsProvider>,
            clinical_trials: Arc::new(ClinicalTrialsGovProvider::new()),
            institutional_holdings: sec_13f as Arc<dyn InstitutionalHoldingsProvider>,
            press_releases: Arc::new(RssPressReleaseProvider::new()),
            target_biology: Arc::new(OpenTargetsProvider::new()),
            literature: Arc::new(EuropePmcProvider::new()),
            open_fda: Arc::new(OpenFdaApiProvider::new()),
            chembl: Arc::new(EbiChEmblProvider::new()),
            tissue_expression: Arc::new(GtexHpaProvider::new()),
            pathway_provider: Arc::new(ReactomePathwayProvider::new()),
        }
    }
}

/// RAII guard that releases an in-flight sync key when dropped.
pub(crate) struct SyncGuard {
    in_flight: Arc<Mutex<HashSet<(AssetId, &'static str)>>>,
    key: (AssetId, &'static str),
}

impl Drop for SyncGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.in_flight.lock() {
            set.remove(&self.key);
        }
    }
}

/// RAII guard that releases an in-flight 13F fund sync key when dropped.
pub(super) struct FundSyncGuard {
    in_flight: Arc<Mutex<HashSet<TrackedFundId>>>,
    fund_id: TrackedFundId,
}

impl Drop for FundSyncGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.in_flight.lock() {
            set.remove(&self.fund_id);
        }
    }
}

/// Shared server state. `Store` sits behind a standard `Mutex` and is only
/// ever locked for brief synchronous SQLite operations (never across `.await`).
pub struct AppState<P: MarketDataProvider> {
    store: Arc<Mutex<Store>>,
    provider: Arc<P>,
    research: ResearchServices,
    notifier: Arc<Notifier>,
    in_flight_syncs: Arc<Mutex<HashSet<(AssetId, &'static str)>>>,
    in_flight_fund_syncs: Arc<Mutex<HashSet<TrackedFundId>>>,
    default_cache_ttl: Duration,
}

impl<P: MarketDataProvider> Clone for AppState<P> {
    fn clone(&self) -> Self {
        Self {
            store: Arc::clone(&self.store),
            provider: Arc::clone(&self.provider),
            research: self.research.clone(),
            notifier: Arc::clone(&self.notifier),
            in_flight_syncs: Arc::clone(&self.in_flight_syncs),
            in_flight_fund_syncs: Arc::clone(&self.in_flight_fund_syncs),
            default_cache_ttl: self.default_cache_ttl,
        }
    }
}

impl<P: MarketDataProvider> AppState<P> {
    pub fn new(store: Store, provider: P, default_cache_ttl: Duration) -> Self {
        Self {
            store: Arc::new(Mutex::new(store)),
            provider: Arc::new(provider),
            research: ResearchServices::default(),
            notifier: Arc::new(Notifier::new()),
            in_flight_syncs: Arc::new(Mutex::new(HashSet::new())),
            in_flight_fund_syncs: Arc::new(Mutex::new(HashSet::new())),
            default_cache_ttl,
        }
    }

    pub fn with_research_services(mut self, research: ResearchServices) -> Self {
        self.research = research;
        self
    }

    pub fn research_services(&self) -> &ResearchServices {
        &self.research
    }

    pub(crate) fn store_arc(&self) -> &Arc<Mutex<Store>> {
        &self.store
    }

    pub(crate) fn provider_ref(&self) -> &P {
        &self.provider
    }

    pub(crate) fn notifier(&self) -> &Notifier {
        &self.notifier
    }

    fn lock_store(&self) -> Result<std::sync::MutexGuard<'_, Store>, ApiError> {
        self.store
            .lock()
            .map_err(|_| ApiError::Internal("database lock poisoned".into()))
    }

    pub(super) fn with_store<T>(
        &self,
        f: impl FnOnce(&Store) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let store = self.lock_store()?;
        f(&store)
    }

    pub(crate) fn try_begin_sync(
        &self,
        asset_id: AssetId,
        kind: &'static str,
    ) -> Result<SyncGuard, ApiError> {
        let mut set = self
            .in_flight_syncs
            .lock()
            .map_err(|_| ApiError::Internal("sync tracker lock poisoned".into()))?;
        let key = (asset_id, kind);
        if !set.insert(key) {
            return Err(ApiError::Conflict(format!(
                "{kind} sync is already in progress for this asset"
            )));
        }
        Ok(SyncGuard {
            in_flight: Arc::clone(&self.in_flight_syncs),
            key,
        })
    }

    pub(super) fn try_begin_fund_sync(
        &self,
        fund_id: TrackedFundId,
    ) -> Result<FundSyncGuard, ApiError> {
        let mut set = self
            .in_flight_fund_syncs
            .lock()
            .map_err(|_| ApiError::Internal("fund sync tracker lock poisoned".into()))?;
        if !set.insert(fund_id) {
            return Err(ApiError::Conflict(
                "13F sync is already in progress for this fund".into(),
            ));
        }
        Ok(FundSyncGuard {
            in_flight: Arc::clone(&self.in_flight_fund_syncs),
            fund_id,
        })
    }

    pub(super) fn is_fund_sync_in_flight(&self, fund_id: TrackedFundId) -> Result<bool, ApiError> {
        let set = self
            .in_flight_fund_syncs
            .lock()
            .map_err(|_| ApiError::Internal("fund sync tracker lock poisoned".into()))?;
        Ok(set.contains(&fund_id))
    }
}

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("{0}")]
    BadRequest(String),

    #[error("{0}")]
    NotFound(String),

    #[error("{0}")]
    Conflict(String),

    #[error("{0}")]
    Unprocessable(String),

    #[error("{0}")]
    BadGateway(String),

    #[error("{0}")]
    Internal(String),
}

impl From<StorageError> for ApiError {
    fn from(err: StorageError) -> Self {
        match &err {
            StorageError::Sqlite(rusqlite::Error::SqliteFailure(sqlite_err, _))
                if sqlite_err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                ApiError::Conflict(err.to_string())
            }
            _ => ApiError::Internal(err.to_string()),
        }
    }
}

impl From<TransactionError> for ApiError {
    fn from(err: TransactionError) -> Self {
        ApiError::BadRequest(err.to_string())
    }
}

impl From<AssetError> for ApiError {
    fn from(err: AssetError) -> Self {
        ApiError::BadRequest(err.to_string())
    }
}

impl From<EngineError> for ApiError {
    fn from(err: EngineError) -> Self {
        ApiError::Unprocessable(err.to_string())
    }
}

impl From<MarketDataError> for ApiError {
    fn from(err: MarketDataError) -> Self {
        match err {
            MarketDataError::NotFound(_) | MarketDataError::FxNotFound { .. } => {
                ApiError::Unprocessable(err.to_string())
            }
            MarketDataError::FetchFailed { .. } | MarketDataError::ProviderUnavailable(_) => {
                ApiError::BadGateway(err.to_string())
            }
        }
    }
}

impl From<ResearchDataError> for ApiError {
    fn from(err: ResearchDataError) -> Self {
        match err {
            ResearchDataError::NotConfigured(msg) => ApiError::Unprocessable(msg),
            ResearchDataError::NotFound { .. } => ApiError::NotFound(err.to_string()),
            ResearchDataError::FetchFailed { .. } | ResearchDataError::ProviderUnavailable(_) => {
                ApiError::BadGateway(err.to_string())
            }
        }
    }
}

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::Domain(e) => ApiError::BadRequest(e.to_string()),
            Error::Engine(e) => e.into(),
            Error::MarketData(e) => e.into(),
            Error::Storage(e) => e.into(),
        }
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self {
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::NotFound(_) => StatusCode::NOT_FOUND,
            ApiError::Conflict(_) => StatusCode::CONFLICT,
            ApiError::Unprocessable(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ApiError::BadGateway(_) => StatusCode::BAD_GATEWAY,
            ApiError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(ErrorBody {
                error: self.to_string(),
            }),
        )
            .into_response()
    }
}

/// Builds the full Axum router with permissive CORS so local frontend dev
/// servers and external clients can talk to `/api/*` directly.
pub fn router<P>(state: AppState<P>) -> Router
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/api/health", get(health))
        .route(
            "/api/command-palette",
            get(command_palette::get_command_palette::<P>),
        )
        .route(
            "/api/portfolios",
            get(portfolios::list_portfolios::<P>).post(portfolios::create_portfolio::<P>),
        )
        .route(
            "/api/portfolios/{id}",
            get(portfolios::get_portfolio::<P>)
                .patch(portfolios::update_portfolio::<P>)
                .delete(portfolios::delete_portfolio::<P>),
        )
        .route(
            "/api/portfolios/{id}/transactions",
            get(transactions::list_transactions::<P>).post(transactions::create_transaction::<P>),
        )
        .route(
            "/api/portfolios/{id}/transactions/{tx_id}",
            delete(transactions::delete_transaction::<P>),
        )
        .route(
            "/api/portfolios/{id}/holdings",
            get(snapshot::get_holdings::<P>),
        )
        .route(
            "/api/portfolios/{id}/snapshot",
            get(snapshot::get_snapshot::<P>),
        )
        .route(
            "/api/portfolios/{id}/performance",
            get(performance::get_performance::<P>),
        )
        .route(
            "/api/assets",
            get(assets::list_assets::<P>).post(assets::create_asset::<P>),
        )
        .route("/api/assets/search", get(assets::search_assets::<P>))
        .route("/api/assets/lookup", get(assets::lookup_asset::<P>))
        .route(
            "/api/assets/{id}",
            get(assets::get_asset::<P>).delete(assets::delete_asset::<P>),
        )
        .route("/api/assets/{id}/quote", get(market::get_asset_quote::<P>))
        .route(
            "/api/assets/{id}/history",
            get(market::get_asset_history::<P>),
        )
        .route(
            "/api/assets/{id}/fundamentals",
            get(market::get_asset_fundamentals::<P>),
        )
        .route(
            "/api/watchlist",
            get(watchlist::list_watchlist::<P>).post(watchlist::add_watchlist_item::<P>),
        )
        .route(
            "/api/watchlist/{asset_id}",
            delete(watchlist::remove_watchlist_item::<P>),
        )
        .route(
            "/api/watchlists",
            get(watchlist::list_watchlists::<P>).post(watchlist::create_watchlist::<P>),
        )
        .route(
            "/api/watchlists/{id}",
            patch(watchlist::rename_watchlist::<P>).delete(watchlist::delete_watchlist::<P>),
        )
        .route(
            "/api/watchlists/{id}/items",
            get(watchlist::list_watchlist_items::<P>).post(watchlist::add_watchlist_member::<P>),
        )
        .route(
            "/api/watchlists/{id}/items/{asset_id}",
            post(watchlist::add_watchlist_member_by_path::<P>)
                .delete(watchlist::remove_watchlist_member::<P>),
        )
        .route(
            "/api/assets/{id}/thesis",
            get(research::get_thesis::<P>).put(research::put_thesis::<P>),
        )
        .route(
            "/api/assets/{id}/notes",
            get(research::list_notes::<P>).post(research::create_note::<P>),
        )
        .route(
            "/api/notes/{note_id}",
            patch(research::update_note::<P>).delete(research::delete_note::<P>),
        )
        .route(
            "/api/assets/{id}/analyst-ratings",
            get(research::list_analyst_ratings::<P>).post(research::create_analyst_rating::<P>),
        )
        .route(
            "/api/analyst-ratings/{rating_id}",
            delete(research::delete_analyst_rating::<P>),
        )
        .route("/api/assets/{id}/filings", get(filings::list_filings::<P>))
        .route(
            "/api/assets/{id}/filings/sync",
            post(filings::sync_filings::<P>),
        )
        .route(
            "/api/assets/{id}/filings/{accession}/documents",
            get(filings::get_filing_documents::<P>),
        )
        .route(
            "/api/assets/{id}/filings/{accession}/fetch-documents",
            post(filings::fetch_filing_documents::<P>),
        )
        .route(
            "/api/assets/{id}/filings/{accession}/extract-readout",
            post(filings::extract_filing_readout::<P>),
        )
        .route(
            "/api/assets/{id}/external-ids/sec-cik",
            put(filings::put_sec_cik::<P>),
        )
        .route(
            "/api/assets/{id}/runway",
            get(filings::get_runway::<P>).put(filings::put_runway::<P>),
        )
        .route(
            "/api/assets/{id}/runway/sync",
            post(filings::sync_runway::<P>),
        )
        .route(
            "/api/assets/{id}/programs",
            get(pipeline::list_programs::<P>).post(pipeline::create_program::<P>),
        )
        .route(
            "/api/programs/{program_id}",
            patch(pipeline::update_program::<P>).delete(pipeline::delete_program::<P>),
        )
        .route(
            "/api/programs/{program_id}/landscape",
            get(pipeline::get_program_landscape::<P>),
        )
        .route(
            "/api/programs/{program_id}/targets",
            get(target_biology::list_program_targets::<P>)
                .post(target_biology::link_program_target::<P>),
        )
        .route(
            "/api/programs/{program_id}/targets/{target_id}",
            delete(target_biology::unlink_program_target::<P>),
        )
        .route(
            "/api/targets",
            get(target_biology::list_targets::<P>).post(target_biology::create_target::<P>),
        )
        .route(
            "/api/targets/{target_id}",
            get(target_biology::get_target::<P>)
                .patch(target_biology::update_target::<P>)
                .delete(target_biology::delete_target::<P>),
        )
        .route(
            "/api/targets/{target_id}/sync",
            post(target_biology::sync_target::<P>),
        )
        .route(
            "/api/opentargets/search",
            get(target_biology::search_open_targets::<P>),
        )
        .route(
            "/api/literature",
            get(target_biology::list_literature::<P>).post(target_biology::save_literature::<P>),
        )
        .route(
            "/api/literature/search",
            get(target_biology::search_literature::<P>),
        )
        .route(
            "/api/literature/sync",
            post(target_biology::sync_literature::<P>),
        )
        .route(
            "/api/literature/{paper_id}",
            patch(target_biology::update_literature::<P>)
                .delete(target_biology::delete_literature::<P>),
        )
        .route(
            "/api/clinicaltrials/search",
            get(pipeline::search_clinical_trials::<P>),
        )
        .route(
            "/api/clinicaltrials/landscape",
            get(pipeline::search_clinical_landscape::<P>),
        )
        .route(
            "/api/assets/{id}/trials",
            get(pipeline::list_trials::<P>).post(pipeline::track_trial::<P>),
        )
        .route(
            "/api/assets/{id}/trials/sync",
            post(pipeline::sync_trials::<P>),
        )
        .route(
            "/api/trials/{trial_id}",
            patch(pipeline::update_trial::<P>).delete(pipeline::delete_trial::<P>),
        )
        .route(
            "/api/trials/{trial_id}/revisions",
            get(pipeline::list_trial_revisions::<P>),
        )
        .route(
            "/api/trials/{trial_id}/readouts",
            get(clinical_evidence::list_trial_readouts::<P>)
                .post(clinical_evidence::create_trial_readout::<P>),
        )
        .route(
            "/api/trials/{trial_id}/readouts/import-ctgov",
            post(clinical_evidence::import_ctgov_readouts::<P>),
        )
        .route(
            "/api/assets/{id}/readouts",
            get(clinical_evidence::list_asset_readouts::<P>),
        )
        .route(
            "/api/readouts/{readout_id}",
            patch(clinical_evidence::update_trial_readout::<P>)
                .delete(clinical_evidence::delete_trial_readout::<P>),
        )
        .route(
            "/api/programs/{program_id}/translational",
            get(clinical_evidence::get_program_translational::<P>)
                .put(clinical_evidence::put_program_translational::<P>),
        )
        .route(
            "/api/openfda/search",
            get(clinical_evidence::search_openfda::<P>),
        )
        .route(
            "/api/programs/{program_id}/fda-labels",
            get(clinical_evidence::list_program_fda_labels::<P>)
                .post(clinical_evidence::pin_program_fda_label::<P>),
        )
        .route(
            "/api/fda-labels/{label_id}",
            patch(clinical_evidence::update_fda_label::<P>)
                .delete(clinical_evidence::delete_fda_label::<P>),
        )
        .route(
            "/api/catalysts",
            get(pipeline::list_cross_portfolio_catalysts::<P>),
        )
        .route(
            "/api/assets/{id}/catalysts",
            get(pipeline::list_asset_catalysts::<P>).post(pipeline::create_catalyst::<P>),
        )
        .route(
            "/api/catalysts/{catalyst_id}",
            patch(pipeline::update_catalyst::<P>).delete(pipeline::delete_catalyst::<P>),
        )
        .route(
            "/api/research/overview",
            get(research::get_research_overview::<P>),
        )
        .route(
            "/api/research/matrix",
            get(filings::get_research_matrix::<P>),
        )
        .route(
            "/api/funds",
            get(funds::list_funds::<P>).post(funds::create_fund::<P>),
        )
        .route("/api/funds/search", get(funds::search_funds::<P>))
        .route("/api/funds/consensus", get(funds::get_funds_consensus::<P>))
        .route(
            "/api/funds/cusip-map/{cusip}",
            put(funds::put_cusip_mapping::<P>),
        )
        .route(
            "/api/funds/{id}",
            patch(funds::update_fund::<P>).delete(funds::delete_fund::<P>),
        )
        .route("/api/funds/{id}/sync", post(funds::sync_fund::<P>))
        .route(
            "/api/funds/{id}/holdings",
            get(funds::get_fund_holdings::<P>),
        )
        .route(
            "/api/funds/{id}/activity",
            get(funds::get_fund_activity::<P>),
        )
        .route(
            "/api/assets/{id}/fund-ownership",
            get(funds::get_asset_fund_ownership::<P>),
        )
        .route(
            "/api/assets/{id}/press-releases",
            get(alerts::list_press_releases::<P>),
        )
        .route(
            "/api/assets/{id}/press-releases/sync",
            post(alerts::sync_press_releases::<P>),
        )
        .route(
            "/api/assets/{id}/feed",
            get(alerts::get_asset_feed::<P>).put(alerts::put_asset_feed::<P>),
        )
        .route(
            "/api/assets/{id}/dossier",
            get(alerts::export_asset_dossier::<P>),
        )
        .route("/api/alerts", get(alerts::list_alerts::<P>))
        .route("/api/alerts/{id}/read", post(alerts::mark_alert_read::<P>))
        .route(
            "/api/alerts/read-all",
            post(alerts::mark_all_alerts_read::<P>),
        )
        .route("/api/alerts/check", post(alerts::check_alerts::<P>))
        .route(
            "/api/alerts/digest",
            get(alerts::preview_weekly_digest::<P>),
        )
        .route(
            "/api/alerts/digest/send",
            post(alerts::send_weekly_digest::<P>),
        )
        .route(
            "/api/alert-policies",
            get(alerts::get_alert_policies::<P>).put(alerts::put_alert_policies::<P>),
        )
        .route(
            "/api/notification-channels",
            get(alerts::list_notification_channels::<P>)
                .post(alerts::create_notification_channel::<P>),
        )
        .route(
            "/api/notification-channels/{id}",
            patch(alerts::update_notification_channel::<P>)
                .delete(alerts::delete_notification_channel::<P>),
        )
        .route(
            "/api/notification-channels/{id}/test",
            post(alerts::test_notification_channel::<P>),
        )
        .route(
            "/api/settings",
            get(research::get_settings::<P>).put(research::put_settings::<P>),
        )
        .merge(catalyst_sizing::routes::<P>())
        .merge(moa_exposure::routes::<P>())
        .merge(forensics::routes::<P>())
        .merge(moa_radar::routes::<P>())
        .merge(protocol_forensics::routes::<P>())
        .merge(causal_synthesis::routes::<P>())
        .merge(quant_forensics::routes::<P>())
        .merge(translational_modality::routes::<P>())
        .merge(asymmetric_alpha::routes::<P>())
        .merge(scorecard::routes::<P>())
        .merge(discovery::routes::<P>())
        .merge(market_calendar::routes::<P>())
        .fallback(serve_static)
        .layer(cors)
        .with_state(state)
}

/// Starts the HTTP server on `addr` with the dual-cadence background poller and graceful Ctrl+C shutdown.
pub async fn serve<P>(addr: SocketAddr, state: AppState<P>) -> Result<(), std::io::Error>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    serve_with_poller(addr, state, true).await
}

/// Starts the HTTP server on `addr`, optionally disabling the background poller
/// (e.g. for deterministic offline UI test runs).
pub async fn serve_with_poller<P>(
    addr: SocketAddr,
    state: AppState<P>,
    enable_poller: bool,
) -> Result<(), std::io::Error>
where
    P: MarketDataProvider + Send + Sync + 'static,
{
    if let Ok(store) = state.store.lock() {
        let _ = store.get_or_create_default_portfolio();
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let poller_handle = enable_poller.then(|| spawn_background_poller(state.clone(), shutdown_rx));
    let res = axum::serve(listener, router(state))
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            let _ = shutdown_tx.send(true);
        })
        .await;
    if let Some(handle) = poller_handle {
        handle.abort();
    }
    res
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

// ---- Health & Embedded Frontend ----

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn serve_static(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    if raw == "api" || raw.starts_with("api/") {
        return ApiError::NotFound(format!("endpoint '/{raw}' not found")).into_response();
    }

    let path = if raw.is_empty() { "index.html" } else { raw };

    if let Some((mime, bytes)) = web_assets::get_web_asset(path) {
        return embedded_file_response(path, mime, bytes);
    }

    // SPA fallback: serve index.html for client-side routes if the web bundle was built.
    if !path.contains('.')
        && let Some((mime, bytes)) = web_assets::get_web_asset("index.html")
    {
        return embedded_file_response("index.html", mime, bytes);
    }

    if raw.is_empty() {
        return Json(HealthResponse {
            status: "ok",
            version: env!("CARGO_PKG_VERSION"),
        })
        .into_response();
    }

    StatusCode::NOT_FOUND.into_response()
}

fn embedded_file_response(path: &str, mime: &'static str, bytes: &'static [u8]) -> Response {
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, cache)
        .body(Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// ---- Shared Helpers ----

pub(super) fn require_row<T>(
    opt: Option<T>,
    what: &str,
    id: impl std::fmt::Display,
) -> Result<T, ApiError> {
    opt.ok_or_else(|| ApiError::NotFound(format!("{what} {id} not found")))
}

pub(super) fn require_asset(store: &Store, id: AssetId) -> Result<Asset, ApiError> {
    require_row(store.get_asset(id)?, "asset", id)
}

pub(super) fn ensure_asset(store: &Store, id: AssetId) -> Result<(), ApiError> {
    require_asset(store, id).map(|_| ())
}

pub(super) fn deleted_or_404(
    deleted: bool,
    what: &str,
    id: impl std::fmt::Display,
) -> Result<StatusCode, ApiError> {
    if deleted {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound(format!("{what} {id} not found")))
    }
}

pub(super) fn opt_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(super) fn validate_optional_http_url(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(trimmed) = opt_trimmed(raw) else {
        return Ok(None);
    };
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(ApiError::BadRequest(
            "url must start with http:// or https://".into(),
        ));
    }
    Ok(Some(trimmed))
}

pub(super) fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

pub(super) fn deserialize_opt_decimal<'de, D>(deserializer: D) -> Result<Option<Decimal>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match Option::<serde_json::Value>::deserialize(deserializer)? {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Decimal::from_str(trimmed)
                    .map(Some)
                    .map_err(serde::de::Error::custom)
            }
        }
        Some(serde_json::Value::Number(n)) => Decimal::from_str(&n.to_string())
            .map(Some)
            .map_err(serde::de::Error::custom),
        Some(other) => Err(serde::de::Error::custom(format!(
            "expected decimal string or number, got {other}"
        ))),
    }
}

pub(super) fn deserialize_req_decimal<'de, D>(deserializer: D) -> Result<Decimal, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_opt_decimal(deserializer)?
        .ok_or_else(|| serde::de::Error::custom("missing required decimal value"))
}

fn require_portfolio(store: &Store, id: PortfolioId) -> Result<Portfolio, ApiError> {
    require_row(store.get_portfolio(id)?, "portfolio", id)
}

fn ensure_portfolio_exists(store: &Store, id: PortfolioId) -> Result<(), ApiError> {
    require_portfolio(store, id).map(|_| ())
}

pub(super) async fn resolve_asset_for_tx<P: MarketDataProvider>(
    state: &AppState<P>,
    asset_id: Option<AssetId>,
    symbol: Option<&str>,
    exchange: Option<&str>,
    allow_auto_register: bool,
) -> Result<Asset, ApiError> {
    if let Some(id) = asset_id {
        let store = state.lock_store()?;
        return store
            .get_asset(id)?
            .ok_or_else(|| ApiError::NotFound(format!("asset {id} not found")));
    }

    let sym = symbol
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::BadRequest("either `asset_id` or `symbol` is required".into()))?;

    {
        let store = state.lock_store()?;
        if let Some(ex) = exchange {
            if let Some(found) = store.find_asset_by_ticker_exchange(sym, ex)? {
                return Ok(found);
            }
        } else {
            if let Some(found) = store.find_asset_by_yahoo_symbol(sym)? {
                return Ok(found);
            }
            let matches = store.find_assets_by_ticker(sym)?;
            if matches.len() == 1 {
                return Ok(matches.into_iter().next().unwrap());
            }
            if matches.len() > 1 {
                let list = matches
                    .iter()
                    .map(|a| format!("{} ({})", a.ticker(), a.exchange()))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(ApiError::BadRequest(format!(
                    "multiple assets match '{sym}': {list} (provide `exchange` or `asset_id`)"
                )));
            }
        }
    }

    if !allow_auto_register {
        return Err(ApiError::NotFound(format!("asset '{sym}' not found")));
    }

    let mut meta = state.provider.lookup_asset(sym).await?;
    if let Some(ex) = exchange {
        meta.exchange = ex.to_string();
    }
    let asset = meta.into_asset();

    let store = state.lock_store()?;
    if let Some(existing) =
        store.find_asset_by_ticker_exchange(asset.ticker().as_str(), asset.exchange())?
    {
        return Ok(existing);
    }
    store.upsert_asset(&asset)?;
    Ok(asset)
}
