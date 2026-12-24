//! Phase 6B REST handlers: SEC EDGAR filings, XBRL cash runway, pro-forma
//! overrides, SEC CIK mapping, and the cross-portfolio Biotech Matrix.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::app::poller::{ResolvedAlertSettings, dispatch_instant_alerts, resolve_asset_scope};
use crate::app::research_providers::sec_edgar::{
    MAX_MATERIAL_DOCS_PER_SYNC, is_business_summary_candidate, is_material_text_candidate,
};
use crate::app::storage::{StorageError, Store, StoredReadoutEndpoint};
use crate::domain::asset::Asset;
use crate::domain::catalyst_valuation::{FinancingTrapFlag, MispricingSignal};
use crate::domain::clinical_evidence::{
    EndpointHierarchy, EndpointType, ReadoutAnalysisPopulation, ReadoutEndpoint,
    ReadoutEndpointType, ReadoutSource, TrialReadout,
};
use crate::domain::operational_forensics::DistressLevel;
use crate::domain::research::{
    AssetExternalId, AssetThesis, BiotechFinancials, CachedSecFilingDocument, Catalyst,
    DrugModality, ExtractedFilingSignals, FilingCategory, FilingReadoutDraft, PROVIDER_SEC_CIK,
    ProgramStage, RunwaySummary, SecFiling, SecFilingDocument, SecFilingDocumentMeta,
    normalize_sec_cik,
};
use crate::domain::scorecard::ScorecardCompactSummary;
use crate::engine::alerts::{evaluate_low_runway_alert, evaluate_sec_filing_alerts, policy_map};
use crate::engine::catalyst_valuation::{
    compute_catalyst_payoff, detect_mispricing_signals, evaluate_catalyst_financing_flags,
    parse_binary_risk_settings, solve_implied_moa_valuation,
};
use crate::engine::filing_extract::{build_readout_draft, extract_filing_signals_with_context};
use crate::engine::funds::{FundLatestQuarter, compute_ticker_fund_ownership};
use crate::engine::operational_forensics::detect_operational_convergence;
use crate::engine::research::{
    FilingTextContext, compute_enterprise_value_usd, compute_pipeline_valuation_with_evidence,
    compute_runway_with_pro_forma, resolve_pro_forma_market_cap,
};
use crate::engine::scorecard::{ScorecardInputs, evaluate_investment_scorecard};
use crate::engine::trial_analysis::compute_lead_trial_rigor;
use crate::ids::{AssetId, ClinicalTrialId, DrugProgramId, TrialReadoutId};
use crate::market_data::{AssetFundamentals, MarketDataProvider, QuoteSummary};

use super::clinical_evidence::BulkEvidenceCache;
use super::pipeline::load_cached_usd_fx_rates;
use super::{ApiError, AppState};

const KEY_SEC_USER_AGENT: &str = "sec_user_agent";
const ENV_SEC_USER_AGENT: &str = "TOME_SEC_USER_AGENT";

// ---- SEC Filings ----

#[derive(Deserialize)]
pub(super) struct ListFilingsQuery {
    category: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct AssetFilingsResponse {
    asset_id: AssetId,
    cik: Option<String>,
    entity_name: Option<String>,
    synced_at: Option<DateTime<Utc>>,
    filings: Vec<SecFiling>,
    document_metas: Vec<SecFilingDocumentMeta>,
}

#[derive(Deserialize, Default)]
pub(super) struct SyncSecRequest {
    #[serde(default)]
    cik: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct FilingsSyncResponse {
    pub(crate) asset_id: AssetId,
    pub(crate) cik: String,
    pub(crate) entity_name: Option<String>,
    pub(crate) total_filings: usize,
    pub(crate) new_filings: usize,
    pub(crate) docs_cached: usize,
    pub(crate) filings: Vec<SecFiling>,
    pub(crate) document_metas: Vec<SecFilingDocumentMeta>,
}

pub(super) async fn list_filings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Query(query): Query<ListFilingsQuery>,
) -> Result<Json<AssetFilingsResponse>, ApiError> {
    let category = match query.category.as_deref().map(str::trim) {
        None | Some("") | Some("all") => None,
        Some(raw) => Some(FilingCategory::from_str(raw).map_err(ApiError::BadRequest)?),
    };

    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;
    let ext = store.get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?;
    let (cik, entity_name, synced_at) = extract_cik_info(ext.as_ref());
    let filings = store.list_sec_filings(asset_id, category, query.limit)?;
    let document_metas = store.list_sec_filing_document_metas(asset_id)?;

    Ok(Json(AssetFilingsResponse {
        asset_id,
        cik,
        entity_name,
        synced_at,
        filings,
        document_metas,
    }))
}

pub(super) async fn sync_filings<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    body: Option<Json<SyncSecRequest>>,
) -> Result<Json<FilingsSyncResponse>, ApiError> {
    let req_cik = body
        .and_then(|Json(r)| r.cik)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let resp = sync_asset_filings_inner(&state, asset_id, req_cik, false).await?;
    Ok(Json(resp))
}

/// Core SEC submissions sync shared by `POST /api/assets/{id}/filings/sync` and the
/// event-driven background poller. When `trigger_xbrl_on_new_financial` is `true`,
/// detecting a newly filed `10-Q`/`10-K`/`20-F`/`40-F` (after baseline sync)
/// immediately triggers an event-driven XBRL runway sync and `LowRunway` alert check.
pub(crate) async fn sync_asset_filings_inner<P: MarketDataProvider>(
    state: &AppState<P>,
    asset_id: AssetId,
    req_cik: Option<String>,
    trigger_xbrl_on_new_financial: bool,
) -> Result<FilingsSyncResponse, ApiError> {
    let _guard = state.try_begin_sync(asset_id, "sec_filings")?;

    let normalized_req_cik = req_cik
        .as_deref()
        .map(normalize_sec_cik)
        .transpose()
        .map_err(ApiError::BadRequest)?;

    let (asset, stored_cik, user_agent) = {
        let store = state.lock_store()?;
        let asset = require_asset(&store, asset_id)?;
        let stored = store
            .get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?
            .map(|e| e.external_id);
        let ua = resolve_sec_user_agent(&store)?;
        (asset, stored, ua)
    };

    let cik_override = normalized_req_cik.as_deref().or(stored_cik.as_deref());
    let result = state
        .research
        .filings
        .fetch_filings(&asset, cik_override, &user_agent)
        .await?;

    let now = Utc::now();

    let (
        new_filings,
        filings,
        resolved_entity_name,
        new_alerts,
        enabled_channels,
        has_new_financial,
        doc_candidates,
    ) = {
        let store = state.lock_store()?;
        let existing_ext = store.get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?;
        let cik_changed = existing_ext
            .as_ref()
            .is_some_and(|e| e.external_id != result.cik);
        let (_, prev_entity_name, prev_filings_synced_at, prev_baseline_accessions) = if cik_changed
        {
            (None, None, None, Vec::new())
        } else {
            extract_cik_info_full(existing_ext.as_ref())
        };
        let was_first_sync = prev_filings_synced_at.is_none();
        let existing_accessions: std::collections::HashSet<String> = if cik_changed {
            store.delete_sec_filings_for_asset(asset_id)?;
            std::collections::HashSet::new()
        } else {
            store
                .list_sec_filings(asset_id, None, None)?
                .into_iter()
                .map(|f| f.accession_number)
                .collect()
        };

        let entity_name = result.entity_name.clone().or(prev_entity_name);
        let cutoff = now.date_naive() - chrono::Duration::days(7);
        let baseline_accessions = if was_first_sync || cik_changed {
            result
                .filings
                .iter()
                .filter(|f| f.filing_date >= cutoff)
                .map(|f| f.accession_number.clone())
                .collect()
        } else {
            prev_baseline_accessions
        };
        let metadata_json = build_cik_metadata_with_baseline(
            entity_name.as_deref(),
            Some(now),
            &baseline_accessions,
        );

        store.upsert_asset_external_id(&AssetExternalId {
            asset_id,
            provider: PROVIDER_SEC_CIK.to_string(),
            external_id: result.cik.clone(),
            metadata_json,
            synced_at: now,
        })?;
        let new_count = store.upsert_sec_filings_batch(&result.filings)?;
        let cached = store.list_sec_filings(asset_id, None, None)?;
        let cached_doc_accessions = store.cached_sec_document_accessions(asset_id)?;
        let doc_candidates =
            select_material_uncached_filings(&cached, &cached_doc_accessions, now.date_naive());

        let mut new_alerts = Vec::new();
        let mut channels = Vec::new();
        let mut has_new_financial = false;
        if !was_first_sync && !cik_changed && new_count > 0 {
            let newly_inserted: Vec<_> = cached
                .iter()
                .filter(|f| !existing_accessions.contains(&f.accession_number))
                .cloned()
                .collect();
            has_new_financial = newly_inserted
                .iter()
                .any(|f| f.category == FilingCategory::Financial);
            if let Some(scope) = resolve_asset_scope(&store, asset_id)? {
                let policies = policy_map(&store.list_alert_policies()?);
                let settings = ResolvedAlertSettings::from_db(&store.list_settings()?);
                let cands = evaluate_sec_filing_alerts(
                    &asset,
                    scope,
                    &newly_inserted,
                    &policies,
                    &settings.eval_config(),
                    now,
                );
                new_alerts = store.insert_alerts_deduped(&cands)?;
                if !new_alerts.is_empty() {
                    channels = store
                        .list_notification_channels()?
                        .into_iter()
                        .filter(|c| c.enabled)
                        .collect();
                }
            }
        }
        (
            new_count,
            cached,
            entity_name,
            new_alerts,
            channels,
            has_new_financial,
            doc_candidates,
        )
    };

    // Fetch & cache stripped plain text of material 8-K / 6-K bodies + Ex. 99.1 / 99.2
    // outside the SQLite lock. Failures here are non-fatal to filings metadata sync.
    let mut docs_cached = 0usize;
    if !doc_candidates.is_empty()
        && let Ok(fetched_docs) = state
            .research
            .filings
            .fetch_filing_documents(&result.cik, &doc_candidates, &user_agent)
            .await
        && !fetched_docs.is_empty()
    {
        let store = state.lock_store()?;
        docs_cached = store.upsert_sec_filing_documents_batch(&fetched_docs)?;
    }

    let document_metas = {
        let store = state.lock_store()?;
        store.list_sec_filing_document_metas(asset_id)?
    };

    if !new_alerts.is_empty() && !enabled_channels.is_empty() {
        let _ = dispatch_instant_alerts(
            state.store_arc(),
            state.notifier(),
            &new_alerts,
            &enabled_channels,
        )
        .await;
    }

    // Event-driven XBRL refresh: only fetch multi-MB companyfacts when a brand-new
    // 10-Q/10-K/20-F financial filing lands.
    if trigger_xbrl_on_new_financial && has_new_financial {
        drop(_guard);
        let _ = sync_asset_runway_inner(state, asset_id, Some(result.cik.clone()), true).await;
    }

    Ok(FilingsSyncResponse {
        asset_id,
        cik: result.cik,
        entity_name: resolved_entity_name,
        total_filings: filings.len(),
        new_filings,
        docs_cached,
        filings,
        document_metas,
    })
}

pub(crate) fn select_material_uncached_filings(
    cached: &[SecFiling],
    cached_doc_accessions: &HashSet<String>,
    today: NaiveDate,
) -> Vec<SecFiling> {
    let cutoff = today - chrono::Duration::days(365);
    let mut selected: Vec<SecFiling> = cached
        .iter()
        .filter(|f| {
            is_material_text_candidate(f)
                && !cached_doc_accessions.contains(&f.accession_number)
                && f.filing_date >= cutoff
        })
        .take(MAX_MATERIAL_DOCS_PER_SYNC)
        .cloned()
        .collect();
    if selected.is_empty() {
        selected = cached
            .iter()
            .filter(|f| {
                is_material_text_candidate(f)
                    && !cached_doc_accessions.contains(&f.accession_number)
            })
            .take(3)
            .cloned()
            .collect();
    }

    // Also cache a compact Item 1 Business & Collaboration/License Agreements excerpt
    // from the single most recent uncached 10-K / 20-F / S-1 / F-1 filing.
    if let Some(latest_business) = cached
        .iter()
        .filter(|f| is_business_summary_candidate(f))
        .max_by(|a, b| {
            let a_is_annual = matches!(
                a.form_type
                    .trim()
                    .to_ascii_uppercase()
                    .trim_end_matches("/A"),
                "10-K" | "20-F"
            );
            let b_is_annual = matches!(
                b.form_type
                    .trim()
                    .to_ascii_uppercase()
                    .trim_end_matches("/A"),
                "10-K" | "20-F"
            );
            a.filing_date
                .cmp(&b.filing_date)
                .then_with(|| a_is_annual.cmp(&b_is_annual))
        })
        && !cached_doc_accessions.contains(&latest_business.accession_number)
        && !selected
            .iter()
            .any(|s| s.accession_number == latest_business.accession_number)
    {
        selected.push(latest_business.clone());
    }

    selected
}

/// Computes an asset's `RunwaySummary` from cached `BiotechFinancials` plus any
/// pre-loaded cached SEC documents (applying post-quarter offerings, greenshoes,
/// debt draws, and pre-funded warrant share counts).
///
/// For recent IPOs / reverse mergers with no XBRL `BiotechFinancials` row yet,
/// synthesizes a pro-forma summary whenever cached SEC filings contain financing
/// proceeds or pre-funded warrants.
pub(crate) fn compute_asset_runway_from_docs(
    asset_id: AssetId,
    fallback_currency: &str,
    financials: Option<&BiotechFinancials>,
    cached_docs: &[CachedSecFilingDocument],
    today: NaiveDate,
) -> Option<RunwaySummary> {
    let ctxs: Vec<FilingTextContext<'_>> = cached_docs
        .iter()
        .map(FilingTextContext::from_cached)
        .collect();
    match financials {
        Some(fin) => Some(compute_runway_with_pro_forma(fin, &ctxs, today)),
        None => {
            if ctxs.is_empty() {
                return None;
            }
            let empty = BiotechFinancials::empty(asset_id, fallback_currency);
            let summary = compute_runway_with_pro_forma(&empty, &ctxs, today);
            if summary.cash_is_pro_forma
                || summary.debt_is_pro_forma
                || summary.pre_funded_warrant_shares.is_some()
                || !summary.post_quarter_financings.is_empty()
            {
                Some(summary)
            } else {
                None
            }
        }
    }
}

/// Loads cached SEC documents for `asset_id` from SQLite and computes its
/// pro-forma-enriched `RunwaySummary`.
pub(crate) fn compute_asset_runway_from_store(
    store: &Store,
    asset_id: AssetId,
    fallback_currency: &str,
    financials: Option<&BiotechFinancials>,
    today: NaiveDate,
) -> Result<Option<RunwaySummary>, StorageError> {
    let docs = store.list_cached_sec_filing_documents(asset_id, Some(100))?;
    Ok(compute_asset_runway_from_docs(
        asset_id,
        fallback_currency,
        financials,
        &docs,
        today,
    ))
}

// ---- Cached 8-K / 6-K & Exhibit 99.1 / 99.2 Document Inspection + Readout Extraction ----

#[derive(Serialize)]
pub(super) struct FilingDocumentDetail {
    #[serde(flatten)]
    document: SecFilingDocument,
    signals: ExtractedFilingSignals,
    readout_draft: FilingReadoutDraft,
}

#[derive(Serialize)]
pub(super) struct TrackedTrialRef {
    id: ClinicalTrialId,
    nct_id: String,
    title: String,
    program_id: Option<DrugProgramId>,
}

#[derive(Serialize)]
pub(super) struct FilingDocumentsResponse {
    asset_id: AssetId,
    accession_number: String,
    filing: Option<SecFiling>,
    documents: Vec<FilingDocumentDetail>,
    tracked_trials: Vec<TrackedTrialRef>,
}

fn build_filing_documents_response(
    store: &Store,
    asset_id: AssetId,
    accession_number: &str,
) -> Result<FilingDocumentsResponse, ApiError> {
    let filing = store.get_sec_filing_by_accession(asset_id, accession_number)?;
    let docs = store.list_sec_filing_documents_for_accession(asset_id, accession_number)?;
    let fdate = filing.as_ref().map(|f| f.filing_date);
    let ftype = filing.as_ref().map(|f| f.form_type.as_str());

    let documents = docs
        .into_iter()
        .map(|document| {
            let signals = extract_filing_signals_with_context(&FilingTextContext {
                plain_text: &document.plain_text,
                filing_date: fdate,
                form_type: ftype.or(Some(document.doc_type.as_str())),
                accession_number: Some(document.accession_number.as_str()),
                doc_role: &document.doc_role,
            });
            let readout_draft = build_readout_draft(&document, fdate, ftype);
            FilingDocumentDetail {
                document,
                signals,
                readout_draft,
            }
        })
        .collect();

    let tracked_trials = store
        .list_clinical_trials(asset_id)?
        .into_iter()
        .map(|t| TrackedTrialRef {
            id: t.id,
            nct_id: t.nct_id,
            title: t.brief_title,
            program_id: t.program_id,
        })
        .collect();

    Ok(FilingDocumentsResponse {
        asset_id,
        accession_number: accession_number.trim().to_string(),
        filing,
        documents,
        tracked_trials,
    })
}

pub(super) async fn get_filing_documents<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((asset_id, accession)): Path<(AssetId, String)>,
) -> Result<Json<FilingDocumentsResponse>, ApiError> {
    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;
    let resp = build_filing_documents_response(&store, asset_id, &accession)?;
    Ok(Json(resp))
}

pub(super) async fn fetch_filing_documents<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((asset_id, accession)): Path<(AssetId, String)>,
) -> Result<Json<FilingDocumentsResponse>, ApiError> {
    let acc = accession.trim().to_string();
    let (filing, cik, user_agent) = {
        let store = state.lock_store()?;
        ensure_asset_exists(&store, asset_id)?;
        let filing = store
            .get_sec_filing_by_accession(asset_id, &acc)?
            .ok_or_else(|| {
                ApiError::NotFound(format!(
                    "SEC filing '{acc}' not found for asset {asset_id}; sync filings first"
                ))
            })?;
        let ext = store
            .get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?
            .ok_or_else(|| {
                ApiError::BadRequest("SEC CIK is not set for this asset; sync filings first".into())
            })?;
        let ua = resolve_sec_user_agent(&store)?;
        (filing, ext.external_id, ua)
    };

    let fetched = state
        .research
        .filings
        .fetch_filing_documents(&cik, &[filing], &user_agent)
        .await?;

    let store = state.lock_store()?;
    if !fetched.is_empty() {
        store.upsert_sec_filing_documents_batch(&fetched)?;
    }
    let resp = build_filing_documents_response(&store, asset_id, &acc)?;
    Ok(Json(resp))
}

#[derive(Deserialize)]
pub(super) struct ExtractFilingReadoutRequest {
    doc_role: String,
    trial_id: ClinicalTrialId,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    readout_date: Option<String>,
    #[serde(default)]
    primary_endpoint_name: Option<String>,
    #[serde(default)]
    endpoint_type: Option<String>,
    #[serde(default)]
    analysis_population: Option<String>,
    #[serde(default)]
    effect_size_label: Option<String>,
    #[serde(default)]
    hazard_ratio: Option<String>,
    #[serde(default)]
    ci_lower: Option<String>,
    #[serde(default)]
    ci_upper: Option<String>,
    #[serde(default)]
    p_value: Option<String>,
    #[serde(default)]
    p_value_is_nominal: Option<bool>,
    #[serde(default)]
    primary_endpoint_met: Option<bool>,
    #[serde(default)]
    is_interim: Option<bool>,
    #[serde(default)]
    raw_notes: Option<String>,
    #[serde(default = "default_true_flag")]
    create_endpoint: bool,
}

fn default_true_flag() -> bool {
    true
}

#[derive(Serialize)]
pub(super) struct ExtractFilingReadoutResponse {
    readout: TrialReadout,
    endpoint: Option<StoredReadoutEndpoint>,
}

pub(super) async fn extract_filing_readout<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path((asset_id, accession)): Path<(AssetId, String)>,
    Json(req): Json<ExtractFilingReadoutRequest>,
) -> Result<(StatusCode, Json<ExtractFilingReadoutResponse>), ApiError> {
    let acc = accession.trim().to_string();
    let role = req.doc_role.trim().to_string();

    let readout_date_override = req
        .readout_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            NaiveDate::parse_from_str(raw, "%Y-%m-%d").map_err(|_| {
                ApiError::BadRequest(format!(
                    "invalid readout_date '{raw}' (expected YYYY-MM-DD)"
                ))
            })
        })
        .transpose()?;
    let hr_override = parse_optional_decimal_field(req.hazard_ratio.as_deref(), "hazard_ratio")?;
    let ci_lo_override = parse_optional_decimal_field(req.ci_lower.as_deref(), "ci_lower")?;
    let ci_hi_override = parse_optional_decimal_field(req.ci_upper.as_deref(), "ci_upper")?;
    let p_override = parse_optional_decimal_field(req.p_value.as_deref(), "p_value")?;

    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;
    let trial = store
        .get_clinical_trial(req.trial_id)?
        .ok_or_else(|| ApiError::NotFound(format!("clinical trial {} not found", req.trial_id)))?;
    if trial.asset_id != asset_id {
        return Err(ApiError::BadRequest(format!(
            "trial {} does not belong to asset {asset_id}",
            req.trial_id
        )));
    }

    let docs = store.list_sec_filing_documents_for_accession(asset_id, &acc)?;
    let doc = docs
        .into_iter()
        .find(|d| d.doc_role == role)
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "cached document role '{role}' not found for accession {acc}"
            ))
        })?;
    let filing = store.get_sec_filing_by_accession(asset_id, &acc)?;
    let draft = build_readout_draft(
        &doc,
        filing.as_ref().map(|f| f.filing_date),
        filing.as_ref().map(|f| f.form_type.as_str()),
    );

    let title = clean_optional(req.title).unwrap_or(draft.title);
    if title.is_empty() {
        return Err(ApiError::BadRequest("title must not be empty".into()));
    }
    let primary_endpoint_name =
        clean_optional(req.primary_endpoint_name).unwrap_or(draft.primary_endpoint_name);
    let ep_type_str = clean_optional(req.endpoint_type).unwrap_or(draft.endpoint_type);
    let endpoint_type =
        ReadoutEndpointType::from_str(&ep_type_str).map_err(ApiError::BadRequest)?;
    let pop_str = clean_optional(req.analysis_population).unwrap_or(draft.analysis_population);
    let analysis_population =
        ReadoutAnalysisPopulation::from_str(&pop_str).map_err(ApiError::BadRequest)?;
    let effect_size_label =
        clean_optional(req.effect_size_label).unwrap_or(draft.effect_size_label);

    let hazard_ratio = hr_override.or(draft.hazard_ratio);
    let ci_lower = ci_lo_override.or(draft.ci_lower);
    let ci_upper = ci_hi_override.or(draft.ci_upper);
    let p_value = p_override.or(draft.p_value);

    if let Some(p) = p_value
        && (p < Decimal::ZERO || p > Decimal::ONE)
    {
        return Err(ApiError::BadRequest(
            "p_value must be between 0 and 1".into(),
        ));
    }
    if let (Some(lo), Some(hi)) = (ci_lower, ci_upper)
        && lo > hi
    {
        return Err(ApiError::BadRequest(
            "ci_lower cannot exceed ci_upper".into(),
        ));
    }

    let now = Utc::now();
    let readout = TrialReadout {
        id: TrialReadoutId::new(),
        trial_id: trial.id,
        asset_id,
        program_id: trial.program_id,
        title,
        readout_date: readout_date_override.or(draft.readout_date),
        source: ReadoutSource::PressRelease,
        source_url: Some(doc.sec_url.clone()),
        is_interim: req.is_interim.unwrap_or(draft.is_interim),
        primary_endpoint_name: primary_endpoint_name.clone(),
        endpoint_type,
        analysis_population,
        effect_size_label,
        hazard_ratio,
        ci_lower,
        ci_upper,
        p_value,
        p_value_is_nominal: req.p_value_is_nominal.unwrap_or(draft.p_value_is_nominal),
        alpha_threshold: None,
        multiplicity_adjusted: false,
        primary_endpoint_met: req.primary_endpoint_met.or(draft.primary_endpoint_met),
        arms: Vec::new(),
        raw_notes: clean_optional(req.raw_notes).unwrap_or(draft.raw_notes),
        created_at: now,
        updated_at: now,
    };
    store.create_trial_readout(&readout)?;

    let endpoint = if req.create_endpoint {
        let ep_kind = match endpoint_type {
            ReadoutEndpointType::TimeToEvent => EndpointType::TimeToEvent,
            ReadoutEndpointType::Continuous => EndpointType::Continuous,
            ReadoutEndpointType::Binary | ReadoutEndpointType::Other => EndpointType::Binary,
        };
        let ep = ReadoutEndpoint {
            id: Uuid::now_v7(),
            readout_id: readout.id,
            endpoint_name: primary_endpoint_name,
            hierarchy: EndpointHierarchy::Primary,
            endpoint_type: ep_kind,
            subgroup_label: None,
            higher_is_better: true,
            drug_n: None,
            drug_events: None,
            ctrl_n: None,
            ctrl_events: None,
            drug_censored: None,
            ctrl_censored: None,
            hazard_ratio,
            ci_low: ci_lower,
            ci_high: ci_upper,
            p_value,
            effect_size: None,
            standard_error: None,
            alpha_threshold: None,
            planned_phase3_n: None,
            planned_phase3_alpha: None,
            notes: format!(
                "Extracted from SEC {} ({} / {})",
                doc.doc_type, doc.filename, doc.accession_number
            ),
        };
        let prog_str = trial.program_id.map(|p| p.to_string());
        Some(store.upsert_readout_endpoint(&trial.nct_id, prog_str.as_deref(), &ep)?)
    } else {
        None
    };

    Ok((
        StatusCode::CREATED,
        Json(ExtractFilingReadoutResponse { readout, endpoint }),
    ))
}

// ---- SEC CIK Manual Override ----

#[derive(Deserialize)]
pub(super) struct PutSecCikRequest {
    cik: Option<String>,
}

#[derive(Serialize)]
pub(super) struct SecCikResponse {
    asset_id: AssetId,
    cik: Option<String>,
}

pub(super) async fn put_sec_cik<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<PutSecCikRequest>,
) -> Result<Json<SecCikResponse>, ApiError> {
    let cleaned = req
        .cik
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(normalize_sec_cik)
        .transpose()
        .map_err(ApiError::BadRequest)?;

    let store = state.lock_store()?;
    ensure_asset_exists(&store, asset_id)?;

    let existing = store.get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?;

    match &cleaned {
        Some(cik) => {
            let cik_changed =
                existing.as_ref().map(|e| e.external_id.as_str()) != Some(cik.as_str());
            if cik_changed {
                store.delete_sec_filings_for_asset(asset_id)?;
            }
            let metadata_json = if cik_changed {
                None
            } else {
                existing.as_ref().and_then(|e| e.metadata_json.clone())
            };
            let synced_at = if cik_changed {
                Utc::now()
            } else {
                existing
                    .as_ref()
                    .map(|e| e.synced_at)
                    .unwrap_or_else(Utc::now)
            };
            store.upsert_asset_external_id(&AssetExternalId {
                asset_id,
                provider: PROVIDER_SEC_CIK.to_string(),
                external_id: cik.clone(),
                metadata_json,
                synced_at,
            })?;
        }
        None => {
            store.delete_asset_external_id(asset_id, PROVIDER_SEC_CIK)?;
            if existing.is_some() {
                store.delete_sec_filings_for_asset(asset_id)?;
            }
        }
    }

    Ok(Json(SecCikResponse {
        asset_id,
        cik: cleaned,
    }))
}

// ---- Biotech Cash Runway & Pro-Forma Overrides ----

#[derive(Serialize)]
pub(crate) struct AssetRunwayResponse {
    asset_id: AssetId,
    cik: Option<String>,
    entity_name: Option<String>,
    financials: Option<BiotechFinancials>,
    summary: Option<RunwaySummary>,
}

#[derive(Deserialize)]
pub(super) struct PutRunwayOverridesRequest {
    #[serde(default)]
    reporting_currency: Option<String>,
    #[serde(default)]
    override_cash: Option<String>,
    #[serde(default)]
    override_debt: Option<String>,
    #[serde(default)]
    override_quarterly_burn: Option<String>,
    #[serde(default)]
    stated_runway_note: Option<String>,
    #[serde(default)]
    shelf_atm_notes: Option<String>,
}

pub(super) async fn get_runway<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
) -> Result<Json<AssetRunwayResponse>, ApiError> {
    let store = state.lock_store()?;
    let asset = require_asset(&store, asset_id)?;
    let ext = store.get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?;
    let (cik, entity_name, _) = extract_cik_info(ext.as_ref());
    let financials = store.get_biotech_financials(asset_id)?;
    let today = Utc::now().date_naive();
    let summary = compute_asset_runway_from_store(
        &store,
        asset_id,
        &asset.currency().to_string(),
        financials.as_ref(),
        today,
    )?;

    Ok(Json(AssetRunwayResponse {
        asset_id,
        cik,
        entity_name,
        financials,
        summary,
    }))
}

pub(super) async fn put_runway<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    Json(req): Json<PutRunwayOverridesRequest>,
) -> Result<Json<AssetRunwayResponse>, ApiError> {
    let override_cash =
        parse_optional_non_negative_decimal(req.override_cash.as_deref(), "override_cash")?;
    let override_debt =
        parse_optional_non_negative_decimal(req.override_debt.as_deref(), "override_debt")?;
    let override_quarterly_burn = parse_optional_decimal_field(
        req.override_quarterly_burn.as_deref(),
        "override_quarterly_burn",
    )?;
    let stated_runway_note = clean_optional(req.stated_runway_note);
    let shelf_atm_notes = clean_optional(req.shelf_atm_notes);
    let requested_ccy = req
        .reporting_currency
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let up = raw.to_ascii_uppercase();
            if up.len() != 3 || !up.bytes().all(|b| b.is_ascii_uppercase()) {
                return Err(ApiError::BadRequest(format!(
                    "invalid reporting_currency '{raw}' (expected 3-letter ISO code like USD or EUR)"
                )));
            }
            Ok(up)
        })
        .transpose()?;

    let now = Utc::now();
    let today = now.date_naive();

    let (cik, entity_name, financials, summary) = {
        let store = state.lock_store()?;
        let asset = require_asset(&store, asset_id)?;
        let ext = store.get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?;
        let (cik, entity_name, _) = extract_cik_info(ext.as_ref());

        let mut fin = store
            .get_biotech_financials(asset_id)?
            .unwrap_or_else(|| BiotechFinancials::empty(asset_id, asset.currency().to_string()));

        if let Some(ccy) = requested_ccy {
            fin.reporting_currency = ccy;
        }
        let runway_override_changed = fin.override_cash != override_cash
            || fin.override_quarterly_burn != override_quarterly_burn;

        fin.override_cash = override_cash;
        fin.override_debt = override_debt;
        fin.override_quarterly_burn = override_quarterly_burn;
        fin.stated_runway_note = stated_runway_note;
        fin.shelf_atm_notes = shelf_atm_notes;

        let has_any_override = fin.override_cash.is_some()
            || fin.override_debt.is_some()
            || fin.override_quarterly_burn.is_some()
            || fin.stated_runway_note.is_some()
            || fin.shelf_atm_notes.is_some();
        fin.override_updated_at = if !has_any_override {
            None
        } else if runway_override_changed || fin.override_updated_at.is_none() {
            Some(now)
        } else {
            fin.override_updated_at
        };

        store.upsert_biotech_financials(&fin)?;
        let summary = compute_asset_runway_from_store(
            &store,
            asset_id,
            &asset.currency().to_string(),
            Some(&fin),
            today,
        )?;
        (cik, entity_name, fin, summary)
    };

    ensure_reporting_currency_fx_cached(&state, &financials.reporting_currency).await;

    Ok(Json(AssetRunwayResponse {
        asset_id,
        cik,
        entity_name,
        financials: Some(financials),
        summary,
    }))
}

pub(super) async fn sync_runway<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
    Path(asset_id): Path<AssetId>,
    body: Option<Json<SyncSecRequest>>,
) -> Result<Json<AssetRunwayResponse>, ApiError> {
    let req_cik = body
        .and_then(|Json(r)| r.cik)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let resp = sync_asset_runway_inner(&state, asset_id, req_cik, false).await?;
    Ok(Json(resp))
}

pub(crate) async fn sync_asset_runway_inner<P: MarketDataProvider>(
    state: &AppState<P>,
    asset_id: AssetId,
    req_cik: Option<String>,
    evaluate_low_runway: bool,
) -> Result<AssetRunwayResponse, ApiError> {
    let _guard = state.try_begin_sync(asset_id, "xbrl_runway")?;

    let normalized_req_cik = req_cik
        .as_deref()
        .map(normalize_sec_cik)
        .transpose()
        .map_err(ApiError::BadRequest)?;

    let (asset, stored_cik, user_agent) = {
        let store = state.lock_store()?;
        let asset = require_asset(&store, asset_id)?;
        let stored = store
            .get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?
            .map(|e| e.external_id);
        let ua = resolve_sec_user_agent(&store)?;
        (asset, stored, ua)
    };

    let cik_override = normalized_req_cik.as_deref().or(stored_cik.as_deref());
    let snap = state
        .research
        .xbrl
        .fetch_xbrl_financials(&asset, cik_override, &user_agent)
        .await?;

    let now = Utc::now();
    let today = now.date_naive();

    let (financials, resolved_entity_name, summary, new_alerts, enabled_channels) = {
        let store = state.lock_store()?;
        let existing_ext = store.get_asset_external_id(asset_id, PROVIDER_SEC_CIK)?;
        let cik_changed = existing_ext
            .as_ref()
            .is_some_and(|e| e.external_id != snap.cik);
        if cik_changed {
            store.delete_sec_filings_for_asset(asset_id)?;
        }

        let (_, prev_entity_name, prev_filings_synced_at, prev_baseline_accessions) = if cik_changed
        {
            (None, None, None, Vec::new())
        } else {
            extract_cik_info_full(existing_ext.as_ref())
        };
        let entity_name = snap.entity_name.clone().or(prev_entity_name);
        let metadata_json = build_cik_metadata_with_baseline(
            entity_name.as_deref(),
            prev_filings_synced_at,
            &prev_baseline_accessions,
        );

        store.upsert_asset_external_id(&AssetExternalId {
            asset_id,
            provider: PROVIDER_SEC_CIK.to_string(),
            external_id: snap.cik.clone(),
            metadata_json,
            synced_at: now,
        })?;
        let fin = store.merge_xbrl_financials(asset_id, &snap, now)?;
        let summary = compute_asset_runway_from_store(
            &store,
            asset_id,
            &asset.currency().to_string(),
            Some(&fin),
            today,
        )?
        .unwrap_or_else(|| compute_runway_with_pro_forma(&fin, &[], today));

        let mut new_alerts = Vec::new();
        let mut channels = Vec::new();
        if evaluate_low_runway && let Some(scope) = resolve_asset_scope(&store, asset_id)? {
            let policies = policy_map(&store.list_alert_policies()?);
            let settings = ResolvedAlertSettings::from_db(&store.list_settings()?);
            if let Some(cand) = evaluate_low_runway_alert(
                &asset,
                scope,
                &summary,
                &policies,
                &settings.eval_config(),
                now,
            ) {
                new_alerts = store.insert_alerts_deduped(&[cand])?;
                if !new_alerts.is_empty() {
                    channels = store
                        .list_notification_channels()?
                        .into_iter()
                        .filter(|c| c.enabled)
                        .collect();
                }
            }
        }
        (fin, entity_name, summary, new_alerts, channels)
    };

    if !new_alerts.is_empty() && !enabled_channels.is_empty() {
        let _ = dispatch_instant_alerts(
            state.store_arc(),
            state.notifier(),
            &new_alerts,
            &enabled_channels,
        )
        .await;
    }

    ensure_reporting_currency_fx_cached(state, &financials.reporting_currency).await;

    Ok(AssetRunwayResponse {
        asset_id,
        cik: Some(snap.cik),
        entity_name: resolved_entity_name,
        financials: Some(financials),
        summary: Some(summary),
    })
}

/// Best-effort fetch & cache of `{CODE}USD=X` into `price_cache` whenever an asset's
/// reporting currency is non-USD and no fresh (<24h) cached rate exists.
/// Keeps Biotech Matrix / pipeline EV valuation zero-network while supporting non-core
/// reporting currencies like `DKK`, `SEK`, `CAD`, `AUD`, and `HKD`.
async fn ensure_reporting_currency_fx_cached<P: MarketDataProvider>(
    state: &AppState<P>,
    reporting_currency: &str,
) {
    let code = reporting_currency.trim().to_ascii_uppercase();
    if code.len() != 3 || code == "USD" {
        return;
    }
    let direct_sym = crate::market_data::FxRates::yahoo_symbol_code(&code, "USD");
    let inverse_sym = crate::market_data::FxRates::yahoo_symbol_code("USD", &code);
    let now = Utc::now();
    let max_age = chrono::Duration::hours(24);

    let needs_fetch = {
        let Ok(store) = state.lock_store() else {
            return;
        };
        let direct_fresh = store
            .get_cached_price(&direct_sym)
            .ok()
            .flatten()
            .is_some_and(|p| now.signed_duration_since(p.as_of) < max_age);
        let inverse_fresh = store
            .get_cached_price(&inverse_sym)
            .ok()
            .flatten()
            .is_some_and(|p| now.signed_duration_since(p.as_of) < max_age);
        !direct_fresh && !inverse_fresh
    };

    if !needs_fetch {
        return;
    }

    if let Ok(rate) = state.provider.fx_rate_code(&code, "USD").await
        && rate > Decimal::ZERO
        && let Ok(store) = state.lock_store()
    {
        let _ = store.upsert_cached_price(&direct_sym, rate, Utc::now());
    }
}

// ---- Cross-Portfolio Biotech Matrix (Cached-First Bulk Rollup) ----

#[derive(Serialize)]
pub(super) struct BiotechMatrixRow {
    asset: Asset,
    is_held: bool,
    is_watchlisted: bool,
    cik: Option<String>,
    thesis: Option<AssetThesis>,
    quote: Option<QuoteSummary>,
    fundamentals: Option<AssetFundamentals>,
    financials: Option<BiotechFinancials>,
    runway: Option<RunwaySummary>,
    filing_count: usize,
    latest_filing_date: Option<NaiveDate>,
    note_count: usize,
    analyst_rating_count: usize,
    lead_stage: Option<ProgramStage>,
    program_count: usize,
    trial_count: usize,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    lead_trial_rigor_score: Option<Decimal>,
    lead_trial_rigor_grade: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    lead_manual_pos_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    lead_evidence_pos_pct: Option<Decimal>,
    lead_translational_grade: Option<String>,
    readout_count: usize,
    fda_boxed_warning_count: usize,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    total_pipeline_value_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    evidence_pipeline_value_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    enterprise_value_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pipeline_to_ev_ratio: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    evidence_pipeline_to_ev_ratio: Option<Decimal>,
    next_catalyst: Option<Catalyst>,
    next_catalyst_days: Option<i64>,
    overdue_catalyst_count: usize,
    tracked_funds_count: usize,
    tracked_funds_added_count: usize,
    targets: Vec<String>,
    lead_modality: Option<DrugModality>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    implied_pos_bear_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    implied_pos_base_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    implied_pos_bull_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    pos_edge_pp: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    up_down_skew: Option<Decimal>,
    financing_flags: Vec<FinancingTrapFlag>,
    mispricing_signals: Vec<MispricingSignal>,
    smart_money_filing_age_days: Option<i64>,
    operational_distress_level: Option<DistressLevel>,
    scorecard: ScorecardCompactSummary,
}

/// Cached-first bulk rollup across all held, watchlisted, and researched assets.
/// Performs zero network I/O, using bulk research rollups and local SQLite cache lookups.
pub(super) async fn get_research_matrix<P: MarketDataProvider>(
    State(state): State<AppState<P>>,
) -> Result<Json<Vec<BiotechMatrixRow>>, ApiError> {
    let today = Utc::now().date_naive();
    let store = state.lock_store()?;

    let held_ids = store.list_held_asset_ids()?;
    let watchlisted_ids = store.list_all_watchlisted_asset_ids()?;
    let theses = store.list_theses()?;
    let financials_list = store.list_biotech_financials()?;
    let filing_counts = store.count_sec_filings_by_asset()?;
    let latest_filing_dates = store.latest_sec_filing_date_by_asset()?;
    let note_counts = store.count_research_notes_by_asset()?;
    let rating_counts = store.count_analyst_ratings_by_asset()?;
    let cik_map = store.list_asset_external_ids_by_provider(PROVIDER_SEC_CIK)?;
    let mut programs_map = store.list_all_drug_programs_grouped()?;
    let mut trials_map = store.list_all_clinical_trials_grouped()?;
    let (mut next_catalysts, overdue_catalyst_counts) =
        store.list_next_upcoming_catalysts_by_asset(today)?;
    let fx = load_cached_usd_fx_rates(&store)?;

    let mut thesis_map: HashMap<AssetId, AssetThesis> = HashMap::with_capacity(theses.len());
    let mut fin_map: HashMap<AssetId, BiotechFinancials> =
        HashMap::with_capacity(financials_list.len());
    let mut included_ids: HashSet<AssetId> = HashSet::new();

    for &id in &held_ids {
        included_ids.insert(id);
    }
    for &id in &watchlisted_ids {
        included_ids.insert(id);
    }
    for t in theses {
        included_ids.insert(t.asset_id);
        thesis_map.insert(t.asset_id, t);
    }
    for f in financials_list {
        included_ids.insert(f.asset_id);
        fin_map.insert(f.asset_id, f);
    }
    for &id in filing_counts.keys() {
        included_ids.insert(id);
    }
    for &id in note_counts.keys() {
        included_ids.insert(id);
    }
    for &id in rating_counts.keys() {
        included_ids.insert(id);
    }
    for &id in programs_map.keys() {
        included_ids.insert(id);
    }
    for &id in trials_map.keys() {
        included_ids.insert(id);
    }
    for &id in next_catalysts.keys() {
        included_ids.insert(id);
    }

    let assets = store.list_assets()?;
    let asset_pairs: Vec<(AssetId, String)> = assets
        .iter()
        .filter(|a| included_ids.contains(&a.id()))
        .map(|a| (a.id(), a.ticker().as_str().to_string()))
        .collect();
    let fund_counts = super::funds::compute_matrix_fund_counts(&store, &asset_pairs)?;

    let included_symbols: Vec<String> = assets
        .iter()
        .filter(|a| included_ids.contains(&a.id()))
        .map(|a| a.market_symbol().trim().to_ascii_uppercase())
        .collect();
    let quote_map = store.list_cached_quotes_by_symbols(&included_symbols)?;
    let fundamentals_map = store.list_cached_fundamentals_by_symbols(&included_symbols)?;
    let mut evidence_cache = BulkEvidenceCache::load(&store)?;
    let mut filings_map = store.list_all_sec_filings_grouped()?;
    let mut cached_docs_map = store.list_all_cached_sec_filing_documents_grouped()?;
    let mut revisions_map = store.list_all_trial_revisions_grouped()?;
    let mut overrides_map = store.list_all_scorecard_overrides_grouped()?;
    let competitive_matrices = store.list_competitive_matrix_sets()?;
    let commercial_models = store.list_all_program_commercial_models()?;
    let ip_profiles = store.list_all_program_ip_exclusivities()?;
    let (_tracked_funds, latest_fund_quarters) = super::funds::load_latest_fund_quarters(&store)?;
    let fund_refs: Vec<FundLatestQuarter<'_>> = latest_fund_quarters
        .iter()
        .map(|item| FundLatestQuarter {
            fund: &item.fund,
            summary: &item.summary,
        })
        .collect();
    let db_settings = store.list_settings()?;
    let binary_settings = parse_binary_risk_settings(&db_settings);
    let ipo_ctx = super::ipo::IpoContext::load(&store)?;
    let smart_money_filing_age_days = store
        .list_all_fund_13f_filings()?
        .into_iter()
        .map(|f| f.filing_date)
        .max()
        .map(|d| (today - d).num_days().max(0));

    let mut rows = Vec::new();
    for asset in assets {
        let id = asset.id();
        if !included_ids.contains(&id) {
            continue;
        }
        let sym_key = asset.market_symbol().trim().to_ascii_uppercase();
        let quote = quote_map.get(&sym_key).cloned();
        let fundamentals = fundamentals_map.get(&sym_key).cloned();
        let financials = fin_map.remove(&id);
        let cached_docs = cached_docs_map.remove(&id).unwrap_or_default();
        let runway = compute_asset_runway_from_docs(
            id,
            &asset.currency().to_string(),
            financials.as_ref(),
            &cached_docs,
            today,
        );
        let cik = cik_map.get(&id).map(|e| e.external_id.clone());

        let programs = programs_map.remove(&id).unwrap_or_default();
        let program_count = programs.len();
        let asset_trials = trials_map.remove(&id).unwrap_or_default();
        let trial_count = asset_trials.len();
        let lead_rigor = compute_lead_trial_rigor(&asset_trials);
        let targets = evidence_cache.target_symbols_for_programs(&programs);
        let reported_mcap = fundamentals
            .as_ref()
            .and_then(|f| f.market_cap)
            .map(Decimal::from);
        let (effective_mcap, _) = resolve_pro_forma_market_cap(
            reported_mcap,
            quote.as_ref().map(|q| q.price),
            runway.as_ref(),
        );
        let mcap_usd = effective_mcap.and_then(|m| {
            fx.rate(asset.currency(), crate::domain::asset::Currency::Usd)
                .map(|r| (m * r).round_dp(2))
        });
        let ev_usd = compute_enterprise_value_usd(
            effective_mcap,
            asset.currency(),
            runway.as_ref().and_then(|r| r.total_cash),
            runway.as_ref().and_then(|r| r.total_debt),
            runway
                .as_ref()
                .map(|r| r.reporting_currency.as_str())
                .or_else(|| financials.as_ref().map(|f| f.reporting_currency.as_str())),
            &fx,
        );
        let evidence_opt = if !programs.is_empty() || trial_count > 0 {
            Some(evidence_cache.assemble_for_asset(id, &programs, &asset_trials))
        } else {
            None
        };
        let empty_calibrations = HashMap::new();
        let cal_ref = evidence_opt
            .as_ref()
            .map_or(&empty_calibrations, |ev| &ev.calibrations);
        let pipe_val = compute_pipeline_valuation_with_evidence(&programs, ev_usd, cal_ref);
        let lead_prog = programs
            .iter()
            .filter(|p| p.stage != ProgramStage::Discontinued && p.is_lead)
            .max_by_key(|p| p.stage.rank())
            .or_else(|| {
                programs
                    .iter()
                    .filter(|p| p.stage != ProgramStage::Discontinued)
                    .max_by_key(|p| p.stage.rank())
            });
        let lead_modality = lead_prog.map(|p| p.modality);
        let lead_manual_pos_pct = lead_prog.and_then(|p| p.probability_of_success);
        let lead_evidence_pos_pct =
            lead_prog.and_then(|p| cal_ref.get(&p.id).map(|c| c.evidence_pos_pct));
        let lead_translational_grade = lead_prog.and_then(|p| {
            evidence_opt
                .as_ref()
                .and_then(|ev| ev.translational_summaries.get(&p.id))
                .and_then(|s| s.grade.clone())
        });
        let readout_count = evidence_opt
            .as_ref()
            .map_or(0, |ev| ev.readout_audits.len());
        let fda_boxed_warning_count = evidence_opt.as_ref().map_or(0, |ev| {
            ev.fda_labels_by_program
                .values()
                .flatten()
                .filter(|l| l.has_boxed_warning)
                .count()
        });
        let next_catalyst = next_catalysts.remove(&id);
        let next_catalyst_days = next_catalyst
            .as_ref()
            .map(|c| (c.target_date - today).num_days());

        let asset_filings = filings_map.remove(&id).unwrap_or_default();
        let asset_revisions = revisions_map.remove(&id).unwrap_or_default();
        let cat_slice: Vec<Catalyst> = next_catalyst.iter().cloned().collect();

        let implied = solve_implied_moa_valuation(
            ev_usd,
            runway.as_ref(),
            &programs,
            cal_ref,
            &cat_slice,
            &asset_revisions,
            today,
            &binary_settings,
        );
        let (up_down_skew, financing_flags) = if let Some(ref cat) = next_catalyst {
            let payoff = compute_catalyst_payoff(
                cat,
                &programs,
                cal_ref,
                mcap_usd,
                ev_usd,
                runway.as_ref(),
                &asset_filings,
                &asset_revisions,
                today,
                &binary_settings,
            );
            (payoff.up_down_skew, payoff.financing_flags)
        } else {
            let mut flags = Vec::new();
            if implied.multi_asset_ambiguity {
                flags.push(FinancingTrapFlag::MultiAssetAttributionAmbiguity);
            }
            if let Some(cat) = cat_slice.first() {
                flags = evaluate_catalyst_financing_flags(
                    cat,
                    ev_usd,
                    runway.as_ref(),
                    &asset_filings,
                    implied.slippage_days_applied,
                    implied.multi_asset_ambiguity,
                    today,
                );
            }
            (None, flags)
        };
        let tracked_funds_count = fund_counts.get(&id).map_or(0, |(c, _)| *c);
        let tracked_funds_added_count = fund_counts.get(&id).map_or(0, |(_, a)| *a);
        let mispricing_signals = detect_mispricing_signals(
            ev_usd,
            &implied,
            &financing_flags,
            tracked_funds_added_count,
            smart_money_filing_age_days,
        );
        let op_report = detect_operational_convergence(
            id,
            &asset_filings,
            &asset_trials,
            &asset_revisions,
            &cat_slice,
            None,
            today,
        );

        let asset_readouts: Vec<TrialReadout> = evidence_opt
            .as_ref()
            .map(|ev| ev.readout_audits.iter().map(|(r, _)| r.clone()).collect())
            .unwrap_or_default();
        let lead_conviction = lead_prog.and_then(|lp| {
            super::causal_synthesis::build_offline_program_conviction_tree(&store, lp.id).ok()
        });
        let fund_ownership = if fund_refs.is_empty() {
            None
        } else {
            Some(compute_ticker_fund_ownership(
                id,
                asset.ticker().as_str(),
                financials.as_ref().and_then(|f| f.shares_outstanding),
                &fund_refs,
            ))
        };
        let asset_overrides = overrides_map.remove(&id).unwrap_or_default();
        let ipo_status = ipo_ctx
            .resolve_for_asset(
                &store,
                &asset,
                Some(&asset_filings),
                fund_ownership.as_ref(),
                runway.as_ref().and_then(|r| r.dilution_1y_pct),
                today,
            )
            .ok()
            .flatten();
        let scorecard = evaluate_investment_scorecard(&ScorecardInputs {
            asset: &asset,
            today,
            evaluated_at: Utc::now(),
            quote: quote.as_ref(),
            fundamentals: fundamentals.as_ref(),
            financials: financials.as_ref(),
            runway: runway.as_ref(),
            programs: &programs,
            catalysts: &cat_slice,
            filings: &asset_filings,
            readouts: &asset_readouts,
            competitive_matrices: &competitive_matrices,
            commercial_models: &commercial_models,
            ip_profiles: &ip_profiles,
            lead_conviction: lead_conviction.as_ref(),
            fund_ownership: fund_ownership.as_ref(),
            enterprise_value_usd: pipe_val.enterprise_value_usd,
            up_down_skew,
            financing_flags: &financing_flags,
            landscape_p23_competitor_count: None,
            overrides: &asset_overrides,
            ipo_status: ipo_status.as_ref(),
        })
        .compact();

        rows.push(BiotechMatrixRow {
            asset,
            is_held: held_ids.contains(&id),
            is_watchlisted: watchlisted_ids.contains(&id),
            cik,
            thesis: thesis_map.remove(&id),
            quote,
            fundamentals,
            financials,
            runway,
            filing_count: filing_counts.get(&id).copied().unwrap_or(0),
            latest_filing_date: latest_filing_dates.get(&id).copied(),
            note_count: note_counts.get(&id).copied().unwrap_or(0),
            analyst_rating_count: rating_counts.get(&id).copied().unwrap_or(0),
            lead_stage: pipe_val.lead_stage,
            program_count,
            trial_count,
            lead_trial_rigor_score: lead_rigor.as_ref().map(|r| r.total),
            lead_trial_rigor_grade: lead_rigor.map(|r| r.grade),
            lead_manual_pos_pct,
            lead_evidence_pos_pct,
            lead_translational_grade,
            readout_count,
            fda_boxed_warning_count,
            total_pipeline_value_usd: pipe_val.total_pipeline_value_usd,
            evidence_pipeline_value_usd: pipe_val.evidence_total_pipeline_value_usd,
            enterprise_value_usd: pipe_val.enterprise_value_usd,
            pipeline_to_ev_ratio: pipe_val.pipeline_to_ev_ratio,
            evidence_pipeline_to_ev_ratio: pipe_val.evidence_pipeline_to_ev_ratio,
            next_catalyst,
            next_catalyst_days,
            overdue_catalyst_count: overdue_catalyst_counts.get(&id).copied().unwrap_or(0),
            tracked_funds_count,
            tracked_funds_added_count,
            targets,
            lead_modality,
            implied_pos_bear_pct: implied.bear_implied_pos_pct,
            implied_pos_base_pct: implied.base_implied_pos_pct,
            implied_pos_bull_pct: implied.bull_implied_pos_pct,
            pos_edge_pp: implied.pos_edge_pp,
            up_down_skew,
            financing_flags,
            mispricing_signals,
            smart_money_filing_age_days,
            operational_distress_level: op_report.distress_level,
            scorecard,
        });
    }

    // Held positions first, then shortest runway (most urgent), then ticker alphabetical.
    rows.sort_by(|a, b| {
        b.is_held
            .cmp(&a.is_held)
            .then_with(|| {
                runway_sort_key(a.runway.as_ref()).cmp(&runway_sort_key(b.runway.as_ref()))
            })
            .then_with(|| a.asset.ticker().as_str().cmp(b.asset.ticker().as_str()))
    });

    Ok(Json(rows))
}

fn runway_sort_key(runway: Option<&RunwaySummary>) -> (u8, Decimal) {
    match runway {
        Some(r) => match r.runway_months {
            Some(m) => (0, m),
            None => match r.status {
                crate::domain::research::RunwayStatus::CashFlowPositive => (1, Decimal::MAX),
                _ => (2, Decimal::MAX),
            },
        },
        None => (3, Decimal::MAX),
    }
}

// ---- Helpers ----

pub(crate) fn resolve_sec_user_agent(store: &Store) -> Result<String, ApiError> {
    if let Ok(env_val) = std::env::var(ENV_SEC_USER_AGENT) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Some(db_val) = store.get_setting(KEY_SEC_USER_AGENT)? {
        let trimmed = db_val.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    Err(ApiError::Unprocessable(
        "SEC User-Agent is not configured. Open Settings (gear icon) and enter a contact email (e.g. 'TomeResearch you@example.com'), or set TOME_SEC_USER_AGENT.".into(),
    ))
}

fn require_asset(store: &Store, asset_id: AssetId) -> Result<Asset, ApiError> {
    store
        .get_asset(asset_id)?
        .ok_or_else(|| ApiError::NotFound(format!("asset {asset_id} not found")))
}

fn ensure_asset_exists(store: &Store, asset_id: AssetId) -> Result<(), ApiError> {
    require_asset(store, asset_id).map(|_| ())
}

fn build_cik_metadata_with_baseline(
    entity_name: Option<&str>,
    filings_synced_at: Option<DateTime<Utc>>,
    baseline_accessions: &[String],
) -> Option<String> {
    let mut map = serde_json::Map::new();
    if let Some(name) = entity_name.map(str::trim).filter(|s| !s.is_empty()) {
        map.insert("entity_name".into(), json!(name));
    }
    if let Some(ts) = filings_synced_at {
        map.insert("filings_synced_at".into(), json!(ts.to_rfc3339()));
    }
    if !baseline_accessions.is_empty() {
        map.insert("baseline_accessions".into(), json!(baseline_accessions));
    }
    if map.is_empty() {
        None
    } else {
        Some(serde_json::Value::Object(map).to_string())
    }
}

pub(crate) fn extract_cik_info(
    ext: Option<&AssetExternalId>,
) -> (Option<String>, Option<String>, Option<DateTime<Utc>>) {
    let (cik, entity, synced, _) = extract_cik_info_full(ext);
    (cik, entity, synced)
}

fn extract_cik_info_full(
    ext: Option<&AssetExternalId>,
) -> (
    Option<String>,
    Option<String>,
    Option<DateTime<Utc>>,
    Vec<String>,
) {
    let Some(e) = ext else {
        return (None, None, None, Vec::new());
    };
    let meta = e
        .metadata_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok());
    let entity_name = meta
        .as_ref()
        .and_then(|v| v.get("entity_name").and_then(|n| n.as_str()))
        .map(str::to_string);
    let filings_synced_at = meta
        .as_ref()
        .and_then(|v| v.get("filings_synced_at").and_then(|n| n.as_str()))
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&Utc));
    let baseline_accessions = meta
        .as_ref()
        .and_then(|v| v.get("baseline_accessions").and_then(|a| a.as_array()))
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    (
        Some(e.external_id.clone()),
        entity_name,
        filings_synced_at,
        baseline_accessions,
    )
}

fn parse_optional_non_negative_decimal(
    raw: Option<&str>,
    field: &str,
) -> Result<Option<Decimal>, ApiError> {
    let Some(val) = parse_optional_decimal_field(raw, field)? else {
        return Ok(None);
    };
    if val < Decimal::ZERO {
        return Err(ApiError::BadRequest(format!(
            "`{field}` cannot be negative"
        )));
    }
    Ok(Some(val))
}

fn parse_optional_decimal_field(
    raw: Option<&str>,
    field: &str,
) -> Result<Option<Decimal>, ApiError> {
    let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let val = Decimal::from_str(text)
        .map_err(|_| ApiError::BadRequest(format!("invalid decimal for `{field}`: '{text}'")))?;
    Ok(Some(val))
}

fn clean_optional(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}
