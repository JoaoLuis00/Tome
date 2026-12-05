use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;

use crate::domain::asset::Currency;
use crate::domain::portfolio::Portfolio;
use crate::ids::PortfolioId;
use crate::market_data::MarketDataProvider;

use super::{ApiError, AppState};

#[derive(Deserialize)]
pub(super) struct CreatePortfolioRequest {
    name: String,
    #[serde(default = "default_usd")]
    base_currency: Currency,
}

#[derive(Deserialize)]
pub(super) struct RenamePortfolioRequest {
    name: String,
}

fn default_usd() -> Currency {
    Currency::Usd
}

pub(super) async fn list_portfolios<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<Portfolio>>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(store.list_portfolios()?))
}

pub(super) async fn create_portfolio<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Json(req): Json<CreatePortfolioRequest>,
) -> Result<(StatusCode, Json<Portfolio>), ApiError> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest(
            "portfolio name cannot be empty".into(),
        ));
    }

    let store = state.lock_store()?;
    if store.find_portfolio_by_name(&name)?.is_some() {
        return Err(ApiError::Conflict(format!(
            "portfolio '{name}' already exists"
        )));
    }
    let portfolio = Portfolio::with_base_currency(name, req.base_currency);
    store.upsert_portfolio(&portfolio)?;
    Ok((StatusCode::CREATED, Json(portfolio)))
}

pub(super) async fn get_portfolio<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<PortfolioId>,
) -> Result<Json<Portfolio>, ApiError> {
    let store = state.lock_store()?;
    let portfolio = store
        .get_portfolio(id)?
        .ok_or_else(|| ApiError::NotFound(format!("portfolio {id} not found")))?;
    Ok(Json(portfolio))
}

pub(super) async fn update_portfolio<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<PortfolioId>,
    Json(req): Json<RenamePortfolioRequest>,
) -> Result<Json<Portfolio>, ApiError> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::BadRequest(
            "portfolio name cannot be empty".into(),
        ));
    }

    let store = state.lock_store()?;
    let existing = store
        .get_portfolio(id)?
        .ok_or_else(|| ApiError::NotFound(format!("portfolio {id} not found")))?;
    if let Some(conflict) = store.find_portfolio_by_name(&name)?
        && conflict.id() != id
    {
        return Err(ApiError::Conflict(format!(
            "portfolio '{name}' already exists"
        )));
    }
    let updated = Portfolio::from_stored(existing.id(), name, existing.base_currency());
    store.upsert_portfolio(&updated)?;
    Ok(Json(updated))
}

pub(super) async fn delete_portfolio<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(id): Path<PortfolioId>,
) -> Result<StatusCode, ApiError> {
    let store = state.lock_store()?;
    if store.get_portfolio(id)?.is_none() {
        return Err(ApiError::NotFound(format!("portfolio {id} not found")));
    }
    store.delete_portfolio(id)?;
    Ok(StatusCode::NO_CONTENT)
}
