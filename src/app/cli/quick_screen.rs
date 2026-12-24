//! Multi-ticker `tome research quick-screen <TICKER...>` CLI handler and shared
//! quote/fundamentals + ClinicalTrials.gov sponsor discovery helpers.

use std::io::Write;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::json;

use crate::app::poller::ResolvedAlertSettings;
use crate::app::server::{
    ResearchServices, build_asset_forensics, build_asset_scorecard,
    compute_asset_runway_from_store, load_cached_usd_fx_rates, load_latest_fund_quarters,
    select_material_uncached_filings,
};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::funds::FundCategory;
use crate::domain::operational_forensics::DistressLevel;
use crate::domain::research::{
    AssetExternalId, CatalystOutcome, ClinicalTrial, PROVIDER_SEC_CIK, RunwayStatus, RunwayTier,
    TrialDiff,
};
use crate::domain::scorecard::ScorecardRuleResult;
use crate::engine::funds::{FundLatestQuarter, compute_ticker_fund_ownership};
use crate::engine::research::{compute_enterprise_value_usd, resolve_pro_forma_market_cap};
use crate::engine::trial_analysis::{
    apply_trial_hit, clean_sponsor_query, is_active_phase1_to_3_trial,
    select_discovered_active_trials,
};
use crate::ids::{AssetId, ClinicalTrialId};
use crate::market_data::MarketDataProvider;

use super::format::{Align, format_compact, format_money, truncate_trimmed};
use super::output::OutputOptions;
use super::{CliError, dedupe_tickers, resolve_existing_asset, resolve_sec_user_agent_cli};

const MAX_DISCOVERED_TRIALS: usize = 15;
const TRIAL_SEARCH_PAGE_SIZE: usize = 30;
const TOP_CATALYSTS_LIMIT: usize = 3;

#[derive(Debug, Default)]
pub(super) struct MarketSyncOutcome {
    pub quote_synced: bool,
    pub fundamentals_synced: bool,
    pub quote_price: Option<Decimal>,
    pub market_cap: Option<u64>,
    pub analyst_target_mean: Option<Decimal>,
    pub quote_error: Option<String>,
    pub fundamentals_error: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct TrialDiscoveryOutcome {
    pub discovered: usize,
    pub error: Option<String>,
}

/// Refreshes cached Yahoo spot quote and fundamentals for `asset`.
pub(super) async fn sync_market_data_for_asset<P: MarketDataProvider>(
    store: &Store,
    provider: &P,
    asset: &Asset,
    fail_fast: bool,
) -> Result<MarketSyncOutcome, CliError> {
    let mut out = MarketSyncOutcome::default();

    match provider.quote_summary(asset).await {
        Ok(q) => {
            store.upsert_cached_quote(asset.market_symbol(), &q)?;
            out.quote_synced = true;
            out.quote_price = Some(q.price);
        }
        Err(e) if fail_fast => return Err(CliError::from(e)),
        Err(e) => out.quote_error = Some(e.to_string()),
    }

    match provider.fundamentals(asset).await {
        Ok(f) => {
            store.upsert_cached_fundamentals(asset.market_symbol(), &f)?;
            out.fundamentals_synced = true;
            out.market_cap = f.market_cap;
            out.analyst_target_mean = f.target_mean;
        }
        Err(e) if fail_fast => return Err(CliError::from(e)),
        Err(e) => out.fundamentals_error = Some(e.to_string()),
    }

    Ok(out)
}

/// Discovers active Phase 1–3 ClinicalTrials.gov studies for a newly tracked asset by sponsor name.
pub(super) async fn discover_active_trials_for_asset(
    store: &Store,
    asset: &Asset,
    entity_name_hint: Option<&str>,
    services: &ResearchServices,
    now: DateTime<Utc>,
) -> Result<TrialDiscoveryOutcome, CliError> {
    let mut candidates: Vec<String> = Vec::new();
    let push_candidate = |list: &mut Vec<String>, raw: &str| {
        let cleaned = clean_sponsor_query(raw);
        if !cleaned.is_empty()
            && !list
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&cleaned))
        {
            list.push(cleaned);
        }
    };

    if let Some(hint) = entity_name_hint {
        push_candidate(&mut candidates, hint);
    } else if let Some(ext) = store.get_asset_external_id(asset.id(), PROVIDER_SEC_CIK)?
        && let Some(raw_meta) = ext.metadata_json.as_deref()
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_meta)
        && let Some(name) = val.get("entity_name").and_then(|v| v.as_str())
    {
        push_candidate(&mut candidates, name);
    }

    // Prefer a real company name over a bare ticker placeholder, falling back only if needed.
    if !asset.name().eq_ignore_ascii_case(asset.ticker().as_str()) || candidates.is_empty() {
        push_candidate(&mut candidates, asset.name());
    }

    let mut last_error: Option<String> = None;
    let mut selected = Vec::new();
    for query in &candidates {
        match services
            .clinical_trials
            .search_studies("", Some(query), TRIAL_SEARCH_PAGE_SIZE)
            .await
        {
            Ok(hits) => {
                selected = select_discovered_active_trials(hits, query, MAX_DISCOVERED_TRIALS);
                if !selected.is_empty() {
                    last_error = None;
                    break;
                }
            }
            Err(e) => {
                last_error = Some(format!("sponsor '{query}': {e}"));
            }
        }
    }

    let mut discovered = 0usize;
    let provider_key = services.clinical_trials.provider_key().to_string();
    for hit in selected {
        if store
            .get_clinical_trial_by_nct(asset.id(), &hit.nct_id)?
            .is_some()
        {
            continue;
        }
        let trial = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: asset.id(),
            program_id: None,
            nct_id: hit.nct_id.clone(),
            brief_title: hit.brief_title,
            phase: hit.phase,
            overall_status: hit.overall_status,
            conditions: hit.conditions,
            interventions: hit.interventions,
            enrollment: hit.enrollment,
            primary_completion_date: hit.primary_completion_date,
            primary_completion_precision: hit.primary_completion_precision,
            completion_date: hit.completion_date,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: hit.protocol,
            endpoint_hardness_override: None,
            source: provider_key.clone(),
            external_id: Some(hit.nct_id),
            last_synced_at: Some(now),
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };
        store.create_clinical_trial(&trial)?;
        discovered += 1;
    }

    Ok(TrialDiscoveryOutcome {
        discovered,
        error: last_error,
    })
}

pub(super) struct TrialRefreshOutcome {
    pub discovered: Option<usize>,
    pub synced: usize,
    pub diffs: Vec<TrialDiff>,
    pub errors: Vec<String>,
}

pub(super) async fn sync_asset_trials(
    store: &Store,
    asset: &Asset,
    entity_name: Option<&str>,
    services: &ResearchServices,
    now: DateTime<Utc>,
) -> Result<TrialRefreshOutcome, CliError> {
    let existing = store.list_clinical_trials(asset.id())?;
    if existing.is_empty() {
        let disc =
            discover_active_trials_for_asset(store, asset, entity_name, services, now).await?;
        return Ok(TrialRefreshOutcome {
            discovered: Some(disc.discovered),
            synced: 0,
            diffs: Vec::new(),
            errors: disc.error.into_iter().collect(),
        });
    }

    let mut updated = Vec::with_capacity(existing.len());
    let mut diffs = Vec::new();
    let mut revisions = Vec::new();
    let mut errors = Vec::new();
    for trial in existing {
        match services.clinical_trials.fetch_study(&trial.nct_id).await {
            Ok(hit) => {
                let (next, diff, rev) = apply_trial_hit(&trial, &hit, now);
                if diff.has_changes() {
                    diffs.push(diff);
                }
                if let Some(r) = rev {
                    revisions.push(r);
                }
                updated.push(next);
            }
            Err(e) => errors.push(format!("{}: {e}", trial.nct_id)),
        }
    }
    let updated_ids = if updated.is_empty() {
        std::collections::HashSet::new()
    } else {
        store.update_clinical_trials_batch(&updated)?
    };
    let persisted_revs: Vec<_> = revisions
        .into_iter()
        .filter(|r| updated_ids.contains(&r.trial_id))
        .collect();
    if !persisted_revs.is_empty() {
        store.insert_trial_revisions(&persisted_revs)?;
    }
    diffs.retain(|d| updated_ids.contains(&d.trial_id));
    Ok(TrialRefreshOutcome {
        discovered: None,
        synced: updated_ids.len(),
        diffs,
        errors,
    })
}

#[derive(Serialize)]
pub(super) struct QuickScreenCliSyncSummary {
    pub quote_synced: bool,
    pub fundamentals_synced: bool,
    pub filings_total: usize,
    pub filings_docs_cached: usize,
    pub xbrl_synced: bool,
    pub trials_discovered: usize,
    pub trials_synced: usize,
    pub prs_fetched: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
struct QuickScreenCatalyst {
    date: NaiveDate,
    date_label: String,
    days_until: i64,
    kind: String,
    title: String,
    source: &'static str,
}

#[derive(Serialize)]
struct QuickScreenScorecardSummary {
    grade: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    score_pct: Option<Decimal>,
    pass_count: usize,
    watch_count: usize,
    fail_count: usize,
    needs_data_count: usize,
    verdict: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    rules: Vec<ScorecardRuleResult>,
}

#[derive(Serialize)]
struct QuickScreenForensicsSummary {
    distress_level: Option<DistressLevel>,
    cluster_count: usize,
    material_8k_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    clusters: Vec<String>,
}

#[derive(Serialize)]
struct QuickScreenSummaryRow {
    ticker: String,
    asset_name: String,
    registered_new: bool,
    currency: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    price: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    fifty_two_week_low: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    fifty_two_week_high: Option<Decimal>,
    market_cap: Option<u64>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pro_forma_market_cap: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    analyst_target_mean: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    cash: Option<Decimal>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    cash_is_pro_forma: bool,
    cash_currency: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    total_debt: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    est_ev_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pre_funded_warrant_shares: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    fully_diluted_shares: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    runway_months: Option<Decimal>,
    runway_tier: Option<RunwayTier>,
    runway_status: Option<RunwayStatus>,
    cash_out_date: Option<NaiveDate>,
    specialist_13f_count: usize,
    total_13f_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    specialist_13f_funds: Vec<String>,
    scorecard: QuickScreenScorecardSummary,
    top_catalysts: Vec<QuickScreenCatalyst>,
    forensics: QuickScreenForensicsSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    sync_summary: Option<QuickScreenCliSyncSummary>,
}

pub(super) async fn resolve_or_register_for_quick_screen<P: MarketDataProvider>(
    store: &Store,
    provider: &P,
    raw_ticker: &str,
    exchange: Option<&str>,
    offline: bool,
    warnings: &mut Vec<String>,
) -> Result<(Asset, bool), CliError> {
    let sym = raw_ticker.trim().to_ascii_uppercase();
    if sym.is_empty() {
        return Err(CliError::InvalidInput(
            "ticker symbol cannot be empty".into(),
        ));
    }

    if let Some(existing) = resolve_existing_asset(store, &sym, exchange)? {
        return Ok((existing, false));
    }

    if !offline {
        match provider.lookup_asset(&sym).await {
            Ok(mut meta) => {
                if let Some(ex) = exchange {
                    meta.exchange = ex.to_string();
                }
                let asset = meta.into_asset();
                if let Some(existing) = store
                    .find_asset_by_ticker_exchange(asset.ticker().as_str(), asset.exchange())?
                {
                    return Ok((existing, false));
                }
                store.upsert_asset(&asset)?;
                return Ok((asset, true));
            }
            Err(e) => {
                warnings.push(format!("Asset lookup fallback: {e}"));
            }
        }
    }

    let exch = exchange
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("NASDAQ");
    let fallback = Asset::new(
        Ticker::new(&sym),
        sym.clone(),
        exch,
        Currency::Usd,
        AssetType::Stock,
    );
    if let Some(existing) =
        store.find_asset_by_ticker_exchange(fallback.ticker().as_str(), fallback.exchange())?
    {
        return Ok((existing, false));
    }
    store.upsert_asset(&fallback)?;
    Ok((fallback, true))
}

pub(super) async fn run_resilient_full_sync<P: MarketDataProvider>(
    store: &Store,
    provider: &P,
    services: &ResearchServices,
    asset: &Asset,
    warnings: &mut Vec<String>,
) -> Result<QuickScreenCliSyncSummary, CliError> {
    let now = Utc::now();
    let mut summary = QuickScreenCliSyncSummary {
        quote_synced: false,
        fundamentals_synced: false,
        filings_total: 0,
        filings_docs_cached: 0,
        xbrl_synced: false,
        trials_discovered: 0,
        trials_synced: 0,
        prs_fetched: 0,
        warnings: Vec::new(),
    };

    // 1. Yahoo Quote + Fundamentals
    let mkt = sync_market_data_for_asset(store, provider, asset, false).await?;
    summary.quote_synced = mkt.quote_synced;
    summary.fundamentals_synced = mkt.fundamentals_synced;
    if let Some(e) = mkt.quote_error {
        warnings.push(format!("Quote sync: {e}"));
    }
    if let Some(e) = mkt.fundamentals_error {
        warnings.push(format!("Fundamentals sync: {e}"));
    }

    let existing_ext = store.get_asset_external_id(asset.id(), PROVIDER_SEC_CIK)?;
    let mut stored_cik = existing_ext.as_ref().map(|e| e.external_id.clone());
    let mut stored_meta = existing_ext.and_then(|e| e.metadata_json);
    let mut active_cik = stored_cik.clone();
    let mut entity_name: Option<String> = stored_meta
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|v| {
            v.get("entity_name")
                .and_then(|n| n.as_str())
                .map(str::to_string)
        });

    // 2. SEC Filings + 8-K/6-K Ex. 99.1/99.2 docs + XBRL Runway
    match resolve_sec_user_agent_cli(store) {
        Ok(ua) => {
            match services
                .filings
                .fetch_filings(asset, active_cik.as_deref(), &ua)
                .await
            {
                Ok(res) => {
                    let cik_changed = stored_cik.as_deref().is_some_and(|prev| prev != res.cik);
                    if cik_changed {
                        store.delete_sec_filings_for_asset(asset.id())?;
                    }
                    active_cik = Some(res.cik.clone());
                    stored_cik = Some(res.cik.clone());
                    if res.entity_name.is_some() {
                        entity_name = res.entity_name.clone();
                    }
                    let mut meta_map = stored_meta
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default();
                    if let Some(name) = entity_name.as_deref() {
                        meta_map.insert("entity_name".into(), json!(name));
                    }
                    meta_map.insert("filings_synced_at".into(), json!(now.to_rfc3339()));
                    let meta = Some(serde_json::Value::Object(meta_map).to_string());
                    stored_meta = meta.clone();
                    store.upsert_asset_external_id(&AssetExternalId {
                        asset_id: asset.id(),
                        provider: PROVIDER_SEC_CIK.to_string(),
                        external_id: res.cik.clone(),
                        metadata_json: meta,
                        synced_at: now,
                    })?;
                    store.upsert_sec_filings_batch(&res.filings)?;
                    let cached = store.list_sec_filings(asset.id(), None, None)?;
                    let cached_doc_acc = store.cached_sec_document_accessions(asset.id())?;
                    let doc_candidates = select_material_uncached_filings(
                        &cached,
                        &cached_doc_acc,
                        now.date_naive(),
                    );
                    if !doc_candidates.is_empty()
                        && let Ok(fetched_docs) = services
                            .filings
                            .fetch_filing_documents(&res.cik, &doc_candidates, &ua)
                            .await
                        && !fetched_docs.is_empty()
                    {
                        summary.filings_docs_cached =
                            store.upsert_sec_filing_documents_batch(&fetched_docs)?;
                    }
                    summary.filings_total = cached.len();
                }
                Err(e) => warnings.push(format!("SEC filings: {e}")),
            }

            match services
                .xbrl
                .fetch_xbrl_financials(asset, active_cik.as_deref(), &ua)
                .await
            {
                Ok(snap) => {
                    let cik_changed = stored_cik.as_deref().is_some_and(|prev| prev != snap.cik);
                    if cik_changed {
                        store.delete_sec_filings_for_asset(asset.id())?;
                        stored_meta = None;
                    }
                    if snap.entity_name.is_some() {
                        entity_name = snap.entity_name.clone();
                    }
                    let mut meta_map = stored_meta
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default();
                    if let Some(name) = entity_name.as_deref() {
                        meta_map.insert("entity_name".into(), json!(name));
                    }
                    let meta = if meta_map.is_empty() {
                        None
                    } else {
                        Some(serde_json::Value::Object(meta_map).to_string())
                    };
                    store.upsert_asset_external_id(&AssetExternalId {
                        asset_id: asset.id(),
                        provider: PROVIDER_SEC_CIK.to_string(),
                        external_id: snap.cik.clone(),
                        metadata_json: meta,
                        synced_at: now,
                    })?;
                    store.merge_xbrl_financials(asset.id(), &snap, now)?;
                    summary.xbrl_synced = true;
                }
                Err(e) => warnings.push(format!("XBRL runway: {e}")),
            }
        }
        Err(e) => warnings.push(format!("SEC sync skipped: {e}")),
    }

    // 3. ClinicalTrials.gov: auto-discover active Phase 1–3 by sponsor or refresh existing NCTs
    let trials_res = sync_asset_trials(store, asset, entity_name.as_deref(), services, now).await?;
    if let Some(disc) = trials_res.discovered {
        summary.trials_discovered = disc;
        for e in trials_res.errors {
            warnings.push(format!("Trials discovery: {e}"));
        }
    } else {
        summary.trials_synced = trials_res.synced;
        for e in trials_res.errors {
            warnings.push(format!("Trial {e}"));
        }
    }

    // 4. Press Releases (best-effort)
    let alert_settings = ResolvedAlertSettings::from_db(&store.list_settings()?);
    let ir_url = store.get_asset_feed(asset.id())?.and_then(|f| f.ir_rss_url);
    match services
        .press_releases
        .fetch_press_releases(asset, ir_url.as_deref(), &alert_settings.pr_keywords)
        .await
    {
        Ok(fetched) => {
            summary.prs_fetched = fetched.len();
            let _ = store.save_press_releases(asset.id(), &fetched)?;
        }
        Err(e) => warnings.push(format!("Press releases: {e}")),
    }

    summary.warnings = warnings.clone();
    Ok(summary)
}

pub(super) struct TrialPcdCatalyst {
    pub date: NaiveDate,
    pub date_label: String,
    pub days_until: i64,
    pub kind: String,
    pub title: String,
}

pub(super) fn collect_trial_pcd_catalysts(
    store: &Store,
    asset_id: AssetId,
    today: NaiveDate,
    limit: usize,
    title_max_chars: usize,
) -> Result<Vec<TrialPcdCatalyst>, CliError> {
    let mut trial_cats: Vec<TrialPcdCatalyst> = store
        .list_clinical_trials(asset_id)?
        .into_iter()
        .filter_map(|t| {
            let pcd = t.primary_completion_date.filter(|&d| d >= today)?;
            let probe = crate::domain::research::ClinicalTrialSearchHit {
                nct_id: t.nct_id.clone(),
                brief_title: t.brief_title.clone(),
                sponsor: String::new(),
                phase: t.phase.clone(),
                overall_status: t.overall_status.clone(),
                conditions: t.conditions.clone(),
                interventions: t.interventions.clone(),
                enrollment: t.enrollment,
                primary_completion_date: t.primary_completion_date,
                primary_completion_precision: t.primary_completion_precision,
                completion_date: t.completion_date,
                protocol: t.protocol.clone(),
            };
            if !is_active_phase1_to_3_trial(&probe) {
                return None;
            }
            Some(TrialPcdCatalyst {
                days_until: (pcd - today).num_days(),
                date: pcd,
                date_label: pcd.to_string(),
                kind: if t.phase.is_empty() {
                    "trial_pcd".to_string()
                } else {
                    t.phase
                },
                title: format!(
                    "{} {}",
                    t.nct_id,
                    truncate_trimmed(&t.brief_title, title_max_chars)
                ),
            })
        })
        .collect();
    trial_cats.sort_by_key(|c| c.date);
    trial_cats.truncate(limit);
    Ok(trial_cats)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_quick_screen<P: MarketDataProvider, W: Write>(
    store: &Store,
    provider: &P,
    services: &ResearchServices,
    tickers: Vec<String>,
    exchange: Option<&str>,
    stage_watchlist: bool,
    offline: bool,
    summary: bool,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let unique_tickers = dedupe_tickers(tickers)?;

    let today = Utc::now().date_naive();
    let default_wl_id = if stage_watchlist {
        Some(store.get_or_create_default_watchlist()?.id)
    } else {
        None
    };

    // Load FX rates once; load 13F quarters after registration/relink so newly registered tickers match.
    let fx = load_cached_usd_fx_rates(store)?;
    let mut latest_quarters_cache = None;

    let mut rows = Vec::with_capacity(unique_tickers.len());

    for raw in unique_tickers {
        let mut warnings = Vec::new();
        let (asset, registered_new) = resolve_or_register_for_quick_screen(
            store,
            provider,
            &raw,
            exchange,
            offline,
            &mut warnings,
        )
        .await?;

        if registered_new {
            let relinked = store.relink_fund_holding_assets()?;
            if relinked > 0 {
                latest_quarters_cache = None;
            }
        }

        if let Some(wl_id) = default_wl_id {
            store.add_watchlist_member(wl_id, asset.id())?;
        }

        let sync_summary = if offline {
            QuickScreenCliSyncSummary {
                quote_synced: false,
                fundamentals_synced: false,
                filings_total: store.list_sec_filings(asset.id(), None, None)?.len(),
                filings_docs_cached: store.cached_sec_document_accessions(asset.id())?.len(),
                xbrl_synced: store.get_biotech_financials(asset.id())?.is_some(),
                trials_discovered: 0,
                trials_synced: store.list_clinical_trials(asset.id())?.len(),
                prs_fetched: 0,
                warnings,
            }
        } else {
            run_resilient_full_sync(store, provider, services, &asset, &mut warnings).await?
        };

        let quote = store.get_cached_quote(asset.market_symbol())?;
        let fundamentals = store.get_cached_fundamentals(asset.market_symbol())?;
        let financials = store.get_biotech_financials(asset.id())?;
        let runway = compute_asset_runway_from_store(
            store,
            asset.id(),
            &asset.currency().to_string(),
            financials.as_ref(),
            today,
        )?;
        let reported_mcap = fundamentals
            .as_ref()
            .and_then(|f| f.market_cap)
            .map(Decimal::from);
        let (effective_mcap, mcap_is_pf) = resolve_pro_forma_market_cap(
            reported_mcap,
            quote.as_ref().map(|q| q.price),
            runway.as_ref(),
        );
        let est_ev_usd = compute_enterprise_value_usd(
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

        if latest_quarters_cache.is_none() {
            let (_tracked_funds, quarters) = load_latest_fund_quarters(store)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            latest_quarters_cache = Some(quarters);
        }
        let fund_refs: Vec<FundLatestQuarter<'_>> = latest_quarters_cache
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|item| FundLatestQuarter {
                fund: &item.fund,
                summary: &item.summary,
            })
            .collect();

        let (specialist_13f_count, total_13f_count, specialist_13f_funds) = if fund_refs.is_empty()
        {
            (0, 0, Vec::new())
        } else {
            let shares_out = financials.as_ref().and_then(|f| f.shares_outstanding);
            let own = compute_ticker_fund_ownership(
                asset.id(),
                asset.ticker().as_str(),
                shares_out,
                &fund_refs,
            );
            let spec_rows: Vec<_> = own
                .rows
                .iter()
                .filter(|r| {
                    r.fund_category == FundCategory::BiotechSpecialist
                        && r.value_usd > Decimal::ZERO
                })
                .collect();
            let spec_names: Vec<String> = spec_rows
                .iter()
                .take(5)
                .map(|r| r.fund_short_name.clone())
                .collect();
            (spec_rows.len(), own.holders_count, spec_names)
        };

        let sc = build_asset_scorecard(store, asset.id(), today, None)
            .map_err(|e| CliError::InvalidInput(e.to_string()))?;
        let scorecard = QuickScreenScorecardSummary {
            grade: sc.overall_grade,
            score_pct: sc.overall_score_pct,
            pass_count: sc.pass_count,
            watch_count: sc.watch_count,
            fail_count: sc.fail_count,
            needs_data_count: sc.needs_data_count,
            verdict: sc.summary_verdict,
            rules: if summary { Vec::new() } else { sc.rules },
        };

        let mut top_catalysts: Vec<QuickScreenCatalyst> = store
            .list_asset_catalysts(asset.id())?
            .into_iter()
            .filter(|c| c.outcome == CatalystOutcome::Upcoming && c.target_date >= today)
            .map(|c| QuickScreenCatalyst {
                days_until: (c.target_date - today).num_days(),
                date: c.target_date,
                date_label: c.date_label,
                kind: c.catalyst_type.as_str().to_string(),
                title: c.title,
                source: "catalyst",
            })
            .collect();
        top_catalysts.sort_by_key(|c| c.date);
        top_catalysts.truncate(TOP_CATALYSTS_LIMIT);

        // If no manual/extracted catalysts exist yet, surface upcoming active trial PCDs.
        if top_catalysts.is_empty() {
            top_catalysts =
                collect_trial_pcd_catalysts(store, asset.id(), today, TOP_CATALYSTS_LIMIT, 48)?
                    .into_iter()
                    .map(|c| QuickScreenCatalyst {
                        days_until: c.days_until,
                        date: c.date,
                        date_label: c.date_label,
                        kind: c.kind,
                        title: c.title,
                        source: "trial_pcd",
                    })
                    .collect();
        }

        let foren = build_asset_forensics(store, asset.id(), today)
            .map_err(|e| CliError::InvalidInput(e.to_string()))?;
        let forensics = QuickScreenForensicsSummary {
            distress_level: foren.distress_level,
            cluster_count: foren.clusters.len(),
            material_8k_count: foren.recent_material_8k_items.len(),
            clusters: foren
                .clusters
                .into_iter()
                .take(3)
                .map(|c| c.title)
                .collect(),
        };

        rows.push(QuickScreenSummaryRow {
            ticker: asset.ticker().as_str().to_string(),
            asset_name: asset.name().to_string(),
            registered_new,
            currency: asset.currency().to_string(),
            price: quote.as_ref().map(|q| q.price),
            fifty_two_week_low: quote.as_ref().and_then(|q| q.fifty_two_week_low),
            fifty_two_week_high: quote.as_ref().and_then(|q| q.fifty_two_week_high),
            market_cap: fundamentals.as_ref().and_then(|f| f.market_cap),
            pro_forma_market_cap: mcap_is_pf.then_some(effective_mcap).flatten(),
            analyst_target_mean: fundamentals.as_ref().and_then(|f| f.target_mean),
            cash: runway.as_ref().and_then(|r| r.total_cash),
            cash_is_pro_forma: runway.as_ref().is_some_and(|r| r.cash_is_pro_forma),
            cash_currency: runway
                .as_ref()
                .map(|r| r.reporting_currency.clone())
                .or_else(|| financials.as_ref().map(|f| f.reporting_currency.clone())),
            total_debt: runway.as_ref().and_then(|r| r.total_debt),
            est_ev_usd,
            pre_funded_warrant_shares: runway.as_ref().and_then(|r| r.pre_funded_warrant_shares),
            fully_diluted_shares: runway.as_ref().and_then(|r| r.fully_diluted_shares),
            runway_months: runway.as_ref().and_then(|r| r.runway_months),
            runway_tier: runway.as_ref().map(|r| r.tier),
            runway_status: runway.as_ref().map(|r| r.status),
            cash_out_date: runway.as_ref().and_then(|r| r.cash_out_date),
            specialist_13f_count,
            total_13f_count,
            specialist_13f_funds,
            scorecard,
            top_catalysts,
            forensics,
            sync_summary: if summary { None } else { Some(sync_summary) },
        });
    }

    if as_json {
        output.write_json(out, &rows)?;
        return Ok(());
    }

    let table_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let price_s = r.price.map(format_money).unwrap_or_else(|| "—".to_string());
            let mcap_s = if let Some(pf) = r.pro_forma_market_cap {
                format!("{}*", format_compact(pf))
            } else {
                r.market_cap
                    .map(|m| format_compact(Decimal::from(m)))
                    .unwrap_or_else(|| "—".to_string())
            };
            let cash_s = r
                .cash
                .map(format_compact)
                .unwrap_or_else(|| "—".to_string());
            let ev_s = r
                .est_ev_usd
                .map(format_compact)
                .unwrap_or_else(|| "—".to_string());
            let runway_s = match r.runway_status {
                Some(RunwayStatus::CashFlowPositive) => "CF+".to_string(),
                Some(RunwayStatus::Burning) => match (r.runway_months, r.runway_tier) {
                    (Some(m), Some(tier)) => format!("{m}m [{tier:?}]"),
                    (Some(m), None) => format!("{m}m"),
                    _ => "—".to_string(),
                },
                _ => "—".to_string(),
            };
            let funds_s = if r.specialist_13f_count > 0 {
                format!("{} spec", r.specialist_13f_count)
            } else if r.total_13f_count > 0 {
                format!("0 spec ({} tot)", r.total_13f_count)
            } else {
                "—".to_string()
            };
            let sc_s = match r.scorecard.score_pct {
                Some(pct) => format!(
                    "{} ({pct}% {}P/{}W/{}F)",
                    r.scorecard.grade,
                    r.scorecard.pass_count,
                    r.scorecard.watch_count,
                    r.scorecard.fail_count
                ),
                None => format!(
                    "{} ({}P/{}W/{}F)",
                    r.scorecard.grade,
                    r.scorecard.pass_count,
                    r.scorecard.watch_count,
                    r.scorecard.fail_count
                ),
            };
            let foren_s = match r.forensics.distress_level {
                Some(DistressLevel::High) => format!("HIGH ({})", r.forensics.cluster_count),
                Some(DistressLevel::Medium) => format!("MED ({})", r.forensics.cluster_count),
                None => "None".to_string(),
            };
            let cat_s = r
                .top_catalysts
                .first()
                .map(|c| {
                    format!(
                        "{} (+{}d) {}",
                        c.date_label,
                        c.days_until,
                        truncate_trimmed(&c.title, 34)
                    )
                })
                .unwrap_or_else(|| "—".to_string());

            vec![
                r.ticker.clone(),
                price_s,
                mcap_s,
                cash_s,
                ev_s,
                runway_s,
                funds_s,
                sc_s,
                foren_s,
                cat_s,
            ]
        })
        .collect();

    write!(
        out,
        "{}",
        output.render_table_or_tsv(
            &[
                "TICKER",
                "PRICE",
                "MKT CAP",
                "CASH",
                "EST EV",
                "RUNWAY",
                "13F",
                "SCORECARD",
                "FORENSICS",
                "NEXT CATALYST",
            ],
            &[
                Align::Left,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Left,
                Align::Left,
                Align::Left,
                Align::Left,
                Align::Left,
            ],
            &table_rows,
        )
    )?;

    let any_warnings = rows
        .iter()
        .filter_map(|r| r.sync_summary.as_ref())
        .any(|s| !s.warnings.is_empty());
    if any_warnings {
        writeln!(out, "\nWarnings:")?;
        for r in &rows {
            if let Some(s) = &r.sync_summary {
                for w in &s.warnings {
                    writeln!(out, "  {}: {w}", r.ticker)?;
                }
            }
        }
    }

    Ok(())
}
