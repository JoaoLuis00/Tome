use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::app::poller::compute_cached_fund_ownership;
use crate::app::storage::Store;
use crate::domain::catalyst_rubric::{CatalystKillSwitchRubric, RubricEvaluation, RubricRevision};
use crate::domain::operational_forensics::OperationalForensicsReport;
use crate::engine::catalyst_rubric::{build_rubric_revision, evaluate_catalyst_rubric};
use crate::engine::clinical_evidence::audit_trial_readout;
use crate::engine::operational_forensics::detect_operational_convergence;
use crate::ids::{AssetId, CatalystId, CatalystRubricId, ClinicalTrialId, DrugProgramId};
use crate::market_data::MarketDataProvider;

use super::clinical_evidence::assemble_asset_program_evidence;
use super::{
    ApiError, AppState, deserialize_double_option, opt_trimmed, require_asset, require_row,
};

pub(super) fn routes<P: MarketDataProvider + Send + Sync + 'static>() -> Router<AppState<P>> {
    Router::new()
        .route("/api/assets/{id}/forensics", get(get_asset_forensics::<P>))
        .route(
            "/api/catalysts/{id}/rubric",
            get(get_catalyst_rubric::<P>)
                .post(create_catalyst_rubric::<P>)
                .patch(update_catalyst_rubric::<P>),
        )
}

pub(crate) fn build_asset_forensics(
    store: &Store,
    asset_id: AssetId,
    today: NaiveDate,
) -> Result<OperationalForensicsReport, ApiError> {
    let asset = require_asset(store, asset_id)?;
    let shares_out = store
        .get_biotech_financials(asset_id)?
        .and_then(|f| f.shares_outstanding);
    let fund_own = compute_cached_fund_ownership(store, &asset, shares_out)?;
    Ok(detect_operational_convergence(
        asset_id,
        &store.list_sec_filings(asset_id, None, Some(250))?,
        &store.list_clinical_trials(asset_id)?,
        &store.list_trial_revisions_for_asset(asset_id)?,
        &store.list_asset_catalysts(asset_id)?,
        fund_own.as_ref(),
        today,
    ))
}

async fn get_asset_forensics<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<OperationalForensicsReport>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(build_asset_forensics(
        &store,
        asset_id,
        Utc::now().date_naive(),
    )?))
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CatalystRubricResponse {
    pub rubric: Option<CatalystKillSwitchRubric>,
    pub revisions: Vec<RubricRevision>,
    pub evaluation: Option<RubricEvaluation>,
}

fn find_linked_readout(
    store: &Store,
    rubric: &CatalystKillSwitchRubric,
) -> Result<
    Option<(
        crate::domain::clinical_evidence::TrialReadout,
        crate::domain::clinical_evidence::ReadoutAuditReport,
    )>,
    ApiError,
> {
    let readouts = match rubric.trial_id {
        Some(tid) => store.list_trial_readouts(tid)?,
        None => store
            .list_asset_readouts(rubric.asset_id)?
            .into_iter()
            .filter(|r| {
                rubric
                    .program_id
                    .is_none_or(|pid| r.program_id == Some(pid))
            })
            .collect(),
    };
    Ok(readouts
        .into_iter()
        .max_by_key(|r| (r.readout_date, r.created_at))
        .map(|r| {
            let audit = audit_trial_readout(&r);
            (r, audit)
        }))
}

fn build_rubric_response(
    store: &Store,
    catalyst_id: CatalystId,
) -> Result<CatalystRubricResponse, ApiError> {
    require_row(store.get_catalyst(catalyst_id)?, "catalyst", catalyst_id)?;
    let Some(rubric) = store.get_catalyst_rubric_by_catalyst(catalyst_id)? else {
        return Ok(CatalystRubricResponse {
            rubric: None,
            revisions: Vec::new(),
            evaluation: None,
        });
    };
    let revisions = store.list_rubric_revisions(rubric.id)?;
    let linked = find_linked_readout(store, &rubric)?;
    let eval = evaluate_catalyst_rubric(&rubric, &revisions, linked.as_ref().map(|(r, a)| (r, a)));
    Ok(CatalystRubricResponse {
        rubric: Some(rubric),
        revisions,
        evaluation: Some(eval),
    })
}

async fn get_catalyst_rubric<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(catalyst_id): Path<CatalystId>,
) -> Result<Json<CatalystRubricResponse>, ApiError> {
    let store = state.lock_store()?;
    Ok(Json(build_rubric_response(&store, catalyst_id)?))
}

#[derive(Deserialize)]
struct CreateRubricRequest {
    #[serde(default)]
    program_id: Option<DrugProgramId>,
    #[serde(default)]
    trial_id: Option<ClinicalTrialId>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    min_delta_pp: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    max_hr: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    max_p_value: Option<Decimal>,
    #[serde(default = "default_true")]
    require_itt: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    max_sae_rate_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    max_ae_discontinuation_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    max_dropout_imbalance_pp: Option<Decimal>,
    #[serde(default)]
    action_on_hit: String,
    #[serde(default)]
    action_on_mixed: String,
    #[serde(default)]
    action_on_kill: String,
    #[serde(default)]
    notes: String,
}

fn default_true() -> bool {
    true
}

async fn create_catalyst_rubric<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(catalyst_id): Path<CatalystId>,
    Json(req): Json<CreateRubricRequest>,
) -> Result<(StatusCode, Json<CatalystRubricResponse>), ApiError> {
    let now = Utc::now();
    let store = state.lock_store()?;
    let catalyst = require_row(store.get_catalyst(catalyst_id)?, "catalyst", catalyst_id)?;
    if store
        .get_catalyst_rubric_by_catalyst(catalyst_id)?
        .is_some()
    {
        return Err(ApiError::Conflict(format!(
            "rubric already locked for catalyst {catalyst_id}; use PATCH to record an audited revision"
        )));
    }
    let program_id = req.program_id.or(catalyst.program_id);
    let trial_id = req.trial_id.or(catalyst.trial_id);
    let programs = store.list_drug_programs(catalyst.asset_id)?;
    let evidence = assemble_asset_program_evidence(&store, catalyst.asset_id, &programs)?;
    let target_prog = program_id
        .and_then(|pid| programs.iter().find(|p| p.id == pid))
        .or_else(|| programs.iter().find(|p| p.is_lead))
        .or_else(|| programs.first());
    let rubric = CatalystKillSwitchRubric {
        id: CatalystRubricId::new(),
        catalyst_id,
        asset_id: catalyst.asset_id,
        program_id,
        trial_id,
        min_delta_pp: req.min_delta_pp,
        max_hr: req.max_hr,
        max_p_value: req.max_p_value,
        require_itt: req.require_itt,
        max_sae_rate_pct: req.max_sae_rate_pct,
        max_ae_discontinuation_pct: req.max_ae_discontinuation_pct,
        max_dropout_imbalance_pp: req.max_dropout_imbalance_pp,
        action_on_hit: req.action_on_hit.trim().to_string(),
        action_on_mixed: req.action_on_mixed.trim().to_string(),
        action_on_kill: req.action_on_kill.trim().to_string(),
        locked_manual_pos_pct: target_prog.and_then(|p| p.probability_of_success),
        locked_evidence_pos_pct: target_prog
            .and_then(|p| evidence.calibrations.get(&p.id))
            .map(|c| c.evidence_pos_pct),
        notes: req.notes.trim().to_string(),
        locked_at: now,
        created_at: now,
        updated_at: now,
    };
    store.insert_catalyst_rubric(&rubric)?;
    Ok((
        StatusCode::CREATED,
        Json(build_rubric_response(&store, catalyst_id)?),
    ))
}

#[derive(Deserialize)]
struct UpdateRubricRequest {
    #[serde(default, deserialize_with = "deserialize_double_option")]
    program_id: Option<Option<DrugProgramId>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    trial_id: Option<Option<ClinicalTrialId>>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal_double")]
    min_delta_pp: Option<Option<Decimal>>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal_double")]
    max_hr: Option<Option<Decimal>>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal_double")]
    max_p_value: Option<Option<Decimal>>,
    #[serde(default)]
    require_itt: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal_double")]
    max_sae_rate_pct: Option<Option<Decimal>>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal_double")]
    max_ae_discontinuation_pct: Option<Option<Decimal>>,
    #[serde(default, deserialize_with = "deserialize_opt_decimal_double")]
    max_dropout_imbalance_pp: Option<Option<Decimal>>,
    #[serde(default)]
    action_on_hit: Option<String>,
    #[serde(default)]
    action_on_mixed: Option<String>,
    #[serde(default)]
    action_on_kill: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

fn deserialize_opt_decimal_double<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<Decimal>>, D::Error> {
    super::deserialize_opt_decimal(d).map(Some)
}

async fn update_catalyst_rubric<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(catalyst_id): Path<CatalystId>,
    Json(req): Json<UpdateRubricRequest>,
) -> Result<Json<CatalystRubricResponse>, ApiError> {
    let now = Utc::now();
    let store = state.lock_store()?;
    let catalyst = require_row(store.get_catalyst(catalyst_id)?, "catalyst", catalyst_id)?;
    let existing = store
        .get_catalyst_rubric_by_catalyst(catalyst_id)?
        .ok_or_else(|| {
            ApiError::NotFound(format!("no locked rubric found for catalyst {catalyst_id}"))
        })?;
    let mut updated = existing.clone();
    if let Some(pid) = req.program_id {
        updated.program_id = pid;
    }
    if let Some(tid) = req.trial_id {
        updated.trial_id = tid;
    }
    if let Some(v) = req.min_delta_pp {
        updated.min_delta_pp = v;
    }
    if let Some(v) = req.max_hr {
        updated.max_hr = v;
    }
    if let Some(v) = req.max_p_value {
        updated.max_p_value = v;
    }
    if let Some(v) = req.require_itt {
        updated.require_itt = v;
    }
    if let Some(v) = req.max_sae_rate_pct {
        updated.max_sae_rate_pct = v;
    }
    if let Some(v) = req.max_ae_discontinuation_pct {
        updated.max_ae_discontinuation_pct = v;
    }
    if let Some(v) = req.max_dropout_imbalance_pp {
        updated.max_dropout_imbalance_pp = v;
    }
    if let Some(v) = req.action_on_hit {
        updated.action_on_hit = v.trim().to_string();
    }
    if let Some(v) = req.action_on_mixed {
        updated.action_on_mixed = v.trim().to_string();
    }
    if let Some(v) = req.action_on_kill {
        updated.action_on_kill = v.trim().to_string();
    }
    if let Some(v) = req.notes {
        updated.notes = v.trim().to_string();
    }
    updated.updated_at = now;

    let has_readout = find_linked_readout(&store, &existing)?.is_some();
    if let Some(mut rev) = build_rubric_revision(&existing, &updated, &catalyst, has_readout, now) {
        if let Some(reason) = opt_trimmed(req.reason.as_deref()) {
            rev.summary = format!("{} (reason: {reason})", rev.summary);
        }
        store.insert_rubric_revision(&rev)?;
    }
    store.update_catalyst_rubric(&updated)?;
    Ok(Json(build_rubric_response(&store, catalyst_id)?))
}
