//! CLI handlers for `tome research ...` (Phase 6B: SEC EDGAR filings & XBRL runway).

use std::collections::{HashMap, HashSet};
use std::io::Write;

use chrono::{Duration, Utc};
use rust_decimal::Decimal;
use rust_decimal::dec;
use serde::Serialize;
use serde_json::json;

use std::str::FromStr;

use crate::app::poller::{ResolvedAlertSettings, build_asset_dossier, resolve_asset_scope};
use crate::app::server::{
    DiscoveryRadarQueryOptions, NameTickerLookup, ResearchServices, build_asset_catalyst_risk,
    build_asset_forensics, build_asset_scorecard, build_discovery_radar_from_store,
    build_offline_calibration_scorecard, build_offline_program_conviction_tree,
    build_offline_program_pk_pd, build_offline_targets_radar, build_offline_trial_safety_forensics,
    build_portfolio_moa_exposure, compute_asset_runway_from_store,
    ensure_sec_company_directory_fresh, parse_discovery_window_days,
    select_material_uncached_filings,
};
use crate::app::storage::{CatalystFilter, Store};
use crate::domain::alerts::NewResearchAlert;
use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::discovery::DiscoveryFeedKind;
use crate::domain::funds::FundCategory;
use crate::domain::research::{
    AssetExternalId, BiotechFinancials, Catalyst, CatalystOutcome, ClinicalTrial,
    ExtractedFilingSignals, FilingReadoutDraft, PROVIDER_SEC_CIK, RunwayStatus, RunwaySummary,
    SecFilingDocument, TrialDiff, normalize_nct_id, normalize_sec_cik,
};
use crate::engine::alerts::{
    evaluate_low_runway_alert, evaluate_press_release_alerts, evaluate_sec_filing_alerts,
    evaluate_trial_shift_alert, policy_map,
};
use crate::engine::discovery::trial_hit_to_inflection;
use crate::engine::dossier::render_dossier_markdown;
use crate::engine::filing_extract::{
    build_readout_draft, extract_filing_highlights, extract_filing_signals,
    extract_filing_signals_with_context, strip_filing_boilerplate,
};
use crate::engine::protocol_forensics::cross_examine_protocols;
use crate::engine::research::{FilingTextContext, compute_runway};
use crate::engine::trial_analysis::apply_trial_hit;
use crate::ids::AssetId;
use crate::market_data::MarketDataProvider;
use crate::research_data::ResearchDataError;

use super::brief::handle_research_brief;
use super::format::format_money;
use super::output::{OutputOptions, render_tsv};
use super::quick_screen::{
    discover_active_trials_for_asset, handle_quick_screen, sync_market_data_for_asset,
};
use super::{CliError, ResearchCommand, require_existing_asset, resolve_portfolio};

const KEY_SEC_USER_AGENT: &str = "sec_user_agent";
const ENV_SEC_USER_AGENT: &str = "TOME_SEC_USER_AGENT";

#[derive(Serialize)]
struct SyncJsonOutput {
    ticker: String,
    cik: Option<String>,
    entity_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quote_synced: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fundamentals_synced: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "rust_decimal::serde::str_option"
    )]
    quote_price: Option<Decimal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    market_cap: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "rust_decimal::serde::str_option"
    )]
    analyst_target_mean: Option<Decimal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quote_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fundamentals_error: Option<String>,
    filings_total: Option<usize>,
    filings_new: Option<usize>,
    filings_docs_cached: Option<usize>,
    runway: Option<RunwaySummary>,
    trials_synced: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trials_discovered: Option<usize>,
    trials_changed: Option<usize>,
    trial_diffs: Vec<TrialDiff>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    trial_errors: Vec<String>,
    prs_fetched: Option<usize>,
    prs_new: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pr_error: Option<String>,
    alerts_created: usize,
}

#[derive(Serialize)]
struct CatalystJsonRow {
    ticker: String,
    asset_name: String,
    scope: &'static str,
    days_until: i64,
    #[serde(flatten)]
    catalyst: Catalyst,
}

#[derive(Serialize)]
struct RunwayJsonOutput {
    ticker: String,
    cik: Option<String>,
    financials: Option<BiotechFinancials>,
    summary: Option<RunwaySummary>,
}

pub(super) async fn handle_research<P: MarketDataProvider, W: Write>(
    action: ResearchCommand,
    store: &Store,
    provider: &P,
    services: &ResearchServices,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    match action {
        ResearchCommand::Sync {
            ticker,
            exchange,
            cik,
            market_only,
            filings_only,
            runway_only,
            trials_only,
            prs_only,
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let sync_market = !filings_only && !runway_only && !trials_only && !prs_only;
            let sync_filings = !market_only && !runway_only && !trials_only && !prs_only;
            let sync_runway = !market_only && !filings_only && !trials_only && !prs_only;
            let sync_trials = !market_only && !filings_only && !runway_only && !prs_only;
            let sync_prs = !market_only && !filings_only && !runway_only && !trials_only;

            let user_agent = if sync_filings || sync_runway {
                Some(resolve_sec_user_agent_cli(store)?)
            } else {
                None
            };

            let normalized_cik = cik
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(normalize_sec_cik)
                .transpose()
                .map_err(CliError::InvalidInput)?;

            let existing_ext = store.get_asset_external_id(asset.id(), PROVIDER_SEC_CIK)?;
            let mut stored_cik = existing_ext.as_ref().map(|e| e.external_id.clone());
            let mut stored_meta = existing_ext.and_then(|e| e.metadata_json);
            let mut active_cik = normalized_cik.or_else(|| stored_cik.clone());
            let mut entity_name: Option<String> = None;
            let mut quote_synced: Option<bool> = None;
            let mut fundamentals_synced: Option<bool> = None;
            let mut quote_price: Option<Decimal> = None;
            let mut market_cap: Option<u64> = None;
            let mut analyst_target_mean: Option<Decimal> = None;
            let mut quote_error: Option<String> = None;
            let mut fundamentals_error: Option<String> = None;
            let mut filings_total: Option<usize> = None;
            let mut filings_new: Option<usize> = None;
            let mut filings_docs_cached: Option<usize> = None;
            let mut runway_summary: Option<RunwaySummary> = None;
            let mut trials_synced: Option<usize> = None;
            let mut trials_discovered: Option<usize> = None;
            let mut trials_changed: Option<usize> = None;
            let mut trial_diffs: Vec<TrialDiff> = Vec::new();
            let mut prs_fetched: Option<usize> = None;
            let mut prs_new: Option<usize> = None;
            let mut alerts_created: usize = 0;

            let now = Utc::now();
            let asset_scope = resolve_asset_scope(store, asset.id())?;
            let alert_policies = policy_map(&store.list_alert_policies()?);
            let alert_settings = ResolvedAlertSettings::from_db(&store.list_settings()?);
            let eval_cfg = alert_settings.eval_config();

            if sync_market {
                let mkt = sync_market_data_for_asset(store, provider, &asset, market_only).await?;
                quote_synced = Some(mkt.quote_synced);
                fundamentals_synced = Some(mkt.fundamentals_synced);
                quote_price = mkt.quote_price;
                market_cap = mkt.market_cap;
                analyst_target_mean = mkt.analyst_target_mean;
                quote_error = mkt.quote_error;
                fundamentals_error = mkt.fundamentals_error;
            }

            if sync_filings {
                let ua = user_agent.as_deref().unwrap_or("");
                let res = services
                    .filings
                    .fetch_filings(&asset, active_cik.as_deref(), ua)
                    .await?;
                let cik_changed = stored_cik.as_deref().is_some_and(|prev| prev != res.cik);
                let prev_meta_obj = if cik_changed {
                    None
                } else {
                    stored_meta
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                        .and_then(|v| v.as_object().cloned())
                };
                let was_first_sync = prev_meta_obj
                    .as_ref()
                    .and_then(|m| m.get("filings_synced_at").and_then(|v| v.as_str()))
                    .is_none();
                let prev_entity_name = prev_meta_obj
                    .as_ref()
                    .and_then(|m| m.get("entity_name").and_then(|v| v.as_str()))
                    .map(str::to_string);
                let prev_baseline_accessions: Vec<String> = prev_meta_obj
                    .as_ref()
                    .and_then(|m| m.get("baseline_accessions").and_then(|v| v.as_array()))
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| item.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();

                let existing_accessions: HashSet<String> = if cik_changed {
                    store.delete_sec_filings_for_asset(asset.id())?;
                    HashSet::new()
                } else {
                    store
                        .list_sec_filings(asset.id(), None, None)?
                        .into_iter()
                        .map(|f| f.accession_number)
                        .collect()
                };
                active_cik = Some(res.cik.clone());
                stored_cik = Some(res.cik.clone());
                if res.entity_name.is_some() {
                    entity_name = res.entity_name.clone();
                } else if entity_name.is_none() {
                    entity_name = prev_entity_name;
                }
                let cutoff = now.date_naive() - chrono::Duration::days(7);
                let baseline_accessions: Vec<String> = if was_first_sync || cik_changed {
                    res.filings
                        .iter()
                        .filter(|f| f.filing_date >= cutoff)
                        .map(|f| f.accession_number.clone())
                        .collect()
                } else {
                    prev_baseline_accessions
                };
                let mut meta_map = serde_json::Map::new();
                if let Some(name) = entity_name.as_deref() {
                    meta_map.insert("entity_name".into(), json!(name));
                }
                meta_map.insert("filings_synced_at".into(), json!(now.to_rfc3339()));
                if !baseline_accessions.is_empty() {
                    meta_map.insert("baseline_accessions".into(), json!(baseline_accessions));
                }
                let meta = Some(serde_json::Value::Object(meta_map).to_string());
                stored_meta = meta.clone();
                store.upsert_asset_external_id(&AssetExternalId {
                    asset_id: asset.id(),
                    provider: PROVIDER_SEC_CIK.to_string(),
                    external_id: res.cik.clone(),
                    metadata_json: meta,
                    synced_at: now,
                })?;
                let new_count = store.upsert_sec_filings_batch(&res.filings)?;
                let cached = store.list_sec_filings(asset.id(), None, None)?;
                let cached_doc_acc = store.cached_sec_document_accessions(asset.id())?;
                let doc_candidates =
                    select_material_uncached_filings(&cached, &cached_doc_acc, now.date_naive());
                let mut docs_cached_count = 0usize;
                if !doc_candidates.is_empty()
                    && let Ok(fetched_docs) = services
                        .filings
                        .fetch_filing_documents(&res.cik, &doc_candidates, ua)
                        .await
                    && !fetched_docs.is_empty()
                {
                    docs_cached_count = store.upsert_sec_filing_documents_batch(&fetched_docs)?;
                }
                if !was_first_sync
                    && !cik_changed
                    && new_count > 0
                    && let Some(scope) = asset_scope
                {
                    let newly_inserted: Vec<_> = cached
                        .iter()
                        .filter(|f| !existing_accessions.contains(&f.accession_number))
                        .cloned()
                        .collect();
                    let cands = evaluate_sec_filing_alerts(
                        &asset,
                        scope,
                        &newly_inserted,
                        &alert_policies,
                        &eval_cfg,
                        now,
                    );
                    alerts_created += store.insert_alerts_deduped(&cands)?.len();
                }
                filings_total = Some(cached.len());
                filings_new = Some(new_count);
                filings_docs_cached = Some(docs_cached_count);
            }

            if sync_runway {
                let ua = user_agent.as_deref().unwrap_or("");
                let snap = services
                    .xbrl
                    .fetch_xbrl_financials(&asset, active_cik.as_deref(), ua)
                    .await?;
                let cik_changed = stored_cik.as_deref().is_some_and(|prev| prev != snap.cik);
                if cik_changed {
                    store.delete_sec_filings_for_asset(asset.id())?;
                    stored_meta = None;
                }
                active_cik = Some(snap.cik.clone());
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
                let fin = store.merge_xbrl_financials(asset.id(), &snap, now)?;
                let summary = compute_asset_runway_from_store(
                    store,
                    asset.id(),
                    &asset.currency().to_string(),
                    Some(&fin),
                    now.date_naive(),
                )?
                .unwrap_or_else(|| compute_runway(&fin, now.date_naive()));
                if let Some(scope) = asset_scope
                    && let Some(cand) = evaluate_low_runway_alert(
                        &asset,
                        scope,
                        &summary,
                        &alert_policies,
                        &eval_cfg,
                        now,
                    )
                {
                    alerts_created += store.insert_alerts_deduped(&[cand])?.len();
                }
                runway_summary = Some(summary);
            }

            let mut trial_errors = Vec::new();
            if sync_trials {
                let existing = store.list_clinical_trials(asset.id())?;
                if existing.is_empty() {
                    let disc = discover_active_trials_for_asset(
                        store,
                        &asset,
                        entity_name.as_deref(),
                        services,
                        now,
                    )
                    .await?;
                    if let Some(err) = disc.error {
                        trial_errors.push(err);
                    }
                    if disc.discovered > 0 || trials_only {
                        trials_discovered = Some(disc.discovered);
                        trials_synced = Some(0);
                        trials_changed = Some(0);
                    }
                } else {
                    let mut updated = Vec::with_capacity(existing.len());
                    let mut revisions = Vec::new();
                    for trial in existing {
                        match services.clinical_trials.fetch_study(&trial.nct_id).await {
                            Ok(hit) => {
                                let (next, diff, rev) = apply_trial_hit(&trial, &hit, now);
                                if diff.has_changes() {
                                    trial_diffs.push(diff);
                                }
                                if let Some(r) = rev {
                                    revisions.push(r);
                                }
                                updated.push(next);
                            }
                            Err(e) => {
                                trial_errors.push(format!("{}: {e}", trial.nct_id));
                            }
                        }
                    }
                    let updated_ids = if !updated.is_empty() {
                        store.update_clinical_trials_batch(&updated)?
                    } else {
                        std::collections::HashSet::new()
                    };
                    let persisted_revs: Vec<_> = revisions
                        .into_iter()
                        .filter(|r| updated_ids.contains(&r.trial_id))
                        .collect();
                    if !persisted_revs.is_empty() {
                        store.insert_trial_revisions(&persisted_revs)?;
                    }
                    trial_diffs.retain(|d| updated_ids.contains(&d.trial_id));
                    if !trial_diffs.is_empty()
                        && let Some(scope) = asset_scope
                    {
                        let latest_trials = store.list_clinical_trials(asset.id())?;
                        let trials_by_id: HashMap<_, _> =
                            latest_trials.iter().map(|t| (t.id, t)).collect();
                        let cands: Vec<NewResearchAlert> = trial_diffs
                            .iter()
                            .filter_map(|d| {
                                let t = trials_by_id.get(&d.trial_id)?;
                                evaluate_trial_shift_alert(
                                    &asset,
                                    scope,
                                    t,
                                    d,
                                    &alert_policies,
                                    now,
                                )
                            })
                            .collect();
                        alerts_created += store.insert_alerts_deduped(&cands)?.len();
                    }
                    trials_synced = Some(updated_ids.len());
                    trials_changed = Some(trial_diffs.len());
                }
            }

            let mut pr_error: Option<String> = None;
            if sync_prs {
                let ir_url = store.get_asset_feed(asset.id())?.and_then(|f| f.ir_rss_url);
                match services
                    .press_releases
                    .fetch_press_releases(&asset, ir_url.as_deref(), &alert_settings.pr_keywords)
                    .await
                {
                    Ok(fetched) => {
                        prs_fetched = Some(fetched.len());
                        let (was_first, inserted) =
                            store.save_press_releases(asset.id(), &fetched)?;
                        if !was_first
                            && !inserted.is_empty()
                            && let Some(scope) = asset_scope
                        {
                            let cands = evaluate_press_release_alerts(
                                &asset,
                                scope,
                                &inserted,
                                &alert_policies,
                                &eval_cfg,
                                now,
                            );
                            alerts_created += store.insert_alerts_deduped(&cands)?.len();
                        }
                        prs_new = Some(inserted.len());
                    }
                    Err(e) if prs_only => return Err(CliError::Research(e)),
                    Err(e) => {
                        pr_error = Some(e.to_string());
                    }
                }
            }

            if as_json {
                let payload = SyncJsonOutput {
                    ticker: asset.ticker().as_str().to_string(),
                    cik: active_cik,
                    entity_name,
                    quote_synced,
                    fundamentals_synced,
                    quote_price,
                    market_cap,
                    analyst_target_mean,
                    quote_error,
                    fundamentals_error,
                    filings_total,
                    filings_new,
                    filings_docs_cached,
                    runway: runway_summary,
                    trials_synced,
                    trials_discovered,
                    trials_changed,
                    trial_diffs,
                    trial_errors,
                    prs_fetched,
                    prs_new,
                    pr_error,
                    alerts_created,
                };
                output.write_json(out, &payload)?;
                return Ok(());
            }

            writeln!(
                out,
                "Synced {} (CIK: {}){}",
                asset.ticker(),
                active_cik.as_deref().unwrap_or("unknown"),
                entity_name
                    .as_deref()
                    .map(|n| format!(" — {n}"))
                    .unwrap_or_default()
            )?;
            if quote_synced == Some(true) || fundamentals_synced == Some(true) {
                let price_str = quote_price
                    .map(|p| format!("{} {}", format_money(p), asset.currency()))
                    .unwrap_or_else(|| "—".to_string());
                let mcap_str = market_cap
                    .map(|m| format!("Mkt Cap {}", format_compact(Decimal::from(m))))
                    .unwrap_or_else(|| "Mkt Cap —".to_string());
                let pt_str = analyst_target_mean
                    .map(|pt| format!(", Mean PT {}", format_money(pt)))
                    .unwrap_or_default();
                writeln!(out, "  Market Data : {price_str} ({mcap_str}{pt_str})")?;
            }
            if let (Some(total), Some(new_c)) = (filings_total, filings_new) {
                let docs_note = filings_docs_cached
                    .filter(|n| *n > 0)
                    .map(|n| format!(", {n} 8-K/6-K docs cached"))
                    .unwrap_or_default();
                writeln!(
                    out,
                    "  SEC Filings : {total} cached ({new_c} new{docs_note})"
                )?;
            }
            if let Some(summary) = &runway_summary {
                write_runway_lines(out, summary)?;
            }
            if let (Some(synced), Some(changed)) = (trials_synced, trials_changed) {
                let disc_note = trials_discovered
                    .filter(|n| *n > 0)
                    .map(|n| format!(", {n} discovered active Ph1–3"))
                    .unwrap_or_default();
                writeln!(
                    out,
                    "  NCT Trials  : {synced} synced ({changed} changed{disc_note})"
                )?;
                for d in &trial_diffs {
                    if d.status_changed {
                        writeln!(
                            out,
                            "    - {} status: {} -> {}",
                            d.nct_id,
                            d.old_status.as_deref().unwrap_or("?"),
                            d.new_status
                        )?;
                    }
                    if d.primary_completion_changed {
                        writeln!(
                            out,
                            "    - {} primary completion: {} -> {}",
                            d.nct_id,
                            d.old_primary_completion_date
                                .map(|dt| dt.to_string())
                                .unwrap_or_else(|| "—".into()),
                            d.new_primary_completion_date
                                .map(|dt| dt.to_string())
                                .unwrap_or_else(|| "—".into()),
                        )?;
                    }
                }
                for err in &trial_errors {
                    writeln!(out, "    ! {err}")?;
                }
            }
            if let (Some(fetched), Some(new_c)) = (prs_fetched, prs_new) {
                writeln!(out, "  Press Rels  : {fetched} fetched ({new_c} new)")?;
            }
            if let Some(err) = pr_error {
                writeln!(out, "  ! PR sync error: {err}")?;
            }
            if alerts_created > 0 {
                writeln!(out, "  Alerts      : {alerts_created} new")?;
            }
            Ok(())
        }
        ResearchCommand::Runway {
            ticker,
            exchange,
            summary: summary_mode,
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let cik = store
                .get_asset_external_id(asset.id(), PROVIDER_SEC_CIK)?
                .map(|e| e.external_id);
            let financials = store.get_biotech_financials(asset.id())?;
            let summary = compute_asset_runway_from_store(
                store,
                asset.id(),
                &asset.currency().to_string(),
                financials.as_ref(),
                Utc::now().date_naive(),
            )?;

            if as_json {
                if summary_mode {
                    let slim = json!({
                        "ticker": asset.ticker().as_str(),
                        "cik": cik,
                        "total_cash": summary.as_ref().and_then(|s| s.total_cash).map(|v| v.to_string()),
                        "quarterly_burn": summary.as_ref().and_then(|s| s.effective_quarterly_burn).map(|v| v.to_string()),
                        "runway_months": summary.as_ref().and_then(|s| s.runway_months).map(|v| v.to_string()),
                        "tier": summary.as_ref().map(|s| s.tier),
                        "status": summary.as_ref().map(|s| s.status),
                        "cash_out_date": summary.as_ref().and_then(|s| s.cash_out_date),
                    });
                    output.write_json(out, &slim)?;
                } else {
                    let payload = RunwayJsonOutput {
                        ticker: asset.ticker().as_str().to_string(),
                        cik,
                        financials,
                        summary,
                    };
                    output.write_json(out, &payload)?;
                }
                return Ok(());
            }

            if output.compact || summary_mode {
                let cash = summary
                    .as_ref()
                    .and_then(|s| s.total_cash)
                    .map(format_compact)
                    .unwrap_or_else(|| "—".into());
                let burn = summary
                    .as_ref()
                    .and_then(|s| s.effective_quarterly_burn)
                    .map(format_compact)
                    .unwrap_or_else(|| "—".into());
                let months = summary
                    .as_ref()
                    .and_then(|s| s.runway_months)
                    .map(|m| format!("{m}m"))
                    .unwrap_or_else(|| "—".into());
                let tier = summary
                    .as_ref()
                    .map(|s| format!("{:?}", s.tier))
                    .unwrap_or_else(|| "—".into());
                writeln!(
                    out,
                    "{}\tcash={cash}\tqburn={burn}\trunway={months}\ttier={tier}",
                    asset.ticker()
                )?;
                return Ok(());
            }

            writeln!(
                out,
                "{} — {} (CIK: {})",
                asset.ticker(),
                asset.name(),
                cik.as_deref().unwrap_or("unset")
            )?;
            match (&financials, &summary) {
                (Some(fin), Some(sum)) => {
                    write_runway_lines(out, sum)?;
                    if let Some(note) = &fin.stated_runway_note {
                        writeln!(out, "  Mgmt Guide  : {note}")?;
                    }
                    if let Some(shelf) = &fin.shelf_atm_notes {
                        writeln!(out, "  Shelf / ATM : {shelf}")?;
                    }
                }
                _ => {
                    writeln!(
                        out,
                        "  No cached financials yet. Run `tome research sync {}` or enter pro-forma overrides in the web UI.",
                        asset.ticker()
                    )?;
                }
            }
            Ok(())
        }
        ResearchCommand::Export {
            ticker,
            exchange,
            md: _,
            json: as_json,
            output: output_path,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let dossier =
                build_asset_dossier(store, asset.id())?.ok_or(CliError::AssetNotFound(ticker))?;

            let rendered = if as_json {
                output.format_json(&dossier)?
            } else {
                render_dossier_markdown(&dossier)
            };

            if let Some(path) = output_path {
                std::fs::write(&path, &rendered)?;
                writeln!(
                    out,
                    "Exported {} dossier ({}) to {}",
                    asset.ticker(),
                    if as_json { "JSON" } else { "Markdown" },
                    path.display()
                )?;
            } else {
                write!(out, "{rendered}")?;
                if !rendered.ends_with('\n') {
                    writeln!(out)?;
                }
            }
            Ok(())
        }
        ResearchCommand::Risk {
            ticker,
            exchange,
            summary: summary_mode,
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let today = Utc::now().date_naive();
            let report = build_asset_catalyst_risk(store, asset.id(), today)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if as_json {
                if summary_mode {
                    let iv = &report.implied_valuation;
                    let slim = json!({
                        "ticker": asset.ticker().as_str(),
                        "bear_implied_pos_pct": iv.bear_implied_pos_pct.map(|v| v.to_string()),
                        "base_implied_pos_pct": iv.base_implied_pos_pct.map(|v| v.to_string()),
                        "bull_implied_pos_pct": iv.bull_implied_pos_pct.map(|v| v.to_string()),
                        "evidence_pos_pct": iv.evidence_pos_pct.map(|v| v.to_string()),
                        "pos_edge_pp": iv.pos_edge_pp.map(|v| v.to_string()),
                        "implied_peak_sales_usd": iv.implied_peak_sales_usd.map(|v| v.to_string()),
                        "mispricing_signals": report.mispricing_signals.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                        "catalyst_payoffs_count": report.catalyst_payoffs.len(),
                    });
                    output.write_json(out, &slim)?;
                } else {
                    output.write_json(out, &report)?;
                }
                return Ok(());
            }
            let iv = &report.implied_valuation;
            if output.compact || summary_mode {
                let sigs: Vec<_> = report
                    .mispricing_signals
                    .iter()
                    .map(|s| s.as_str())
                    .collect();
                writeln!(
                    out,
                    "{}\tpos_bear={}\tpos_base={}\tpos_bull={}\tevidence_pos={}\tpeak_sales={}\tsignals={}",
                    asset.ticker(),
                    iv.bear_implied_pos_pct
                        .map(|v| format!("{v}%"))
                        .unwrap_or_else(|| "—".into()),
                    iv.base_implied_pos_pct
                        .map(|v| format!("{v}%"))
                        .unwrap_or_else(|| "—".into()),
                    iv.bull_implied_pos_pct
                        .map(|v| format!("{v}%"))
                        .unwrap_or_else(|| "—".into()),
                    iv.evidence_pos_pct
                        .map(|v| format!("{v}%"))
                        .unwrap_or_else(|| "—".into()),
                    iv.implied_peak_sales_usd
                        .map(format_compact)
                        .unwrap_or_else(|| "—".into()),
                    if sigs.is_empty() {
                        "none".into()
                    } else {
                        sigs.join(",")
                    },
                )?;
                return Ok(());
            }
            writeln!(
                out,
                "Catalyst Risk & Reverse-Implied Valuation — {} ({})",
                asset.ticker(),
                asset.name()
            )?;
            writeln!(
                out,
                "  Implied PoS (Bear / Base / Bull): {} / {} / {}",
                iv.bear_implied_pos_pct
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "—".into()),
                iv.base_implied_pos_pct
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "—".into()),
                iv.bull_implied_pos_pct
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "—".into()),
            )?;
            if let Some(ev_pos) = iv.evidence_pos_pct {
                let edge = iv
                    .pos_edge_pp
                    .map(|e| format!(" (Edge: {:+}pp)", e))
                    .unwrap_or_default();
                writeln!(out, "  Evidence PoS                    : {ev_pos}%{edge}")?;
            }
            if let Some(peak) = iv.implied_peak_sales_usd {
                writeln!(
                    out,
                    "  Implied Peak Sales              : {} USD",
                    format_compact(peak)
                )?;
            }
            if !report.mispricing_signals.is_empty() {
                let sigs: Vec<_> = report
                    .mispricing_signals
                    .iter()
                    .map(|s| s.as_str())
                    .collect();
                writeln!(
                    out,
                    "  Mispricing Signals              : {}",
                    sigs.join(", ")
                )?;
            }
            for payoff in &report.catalyst_payoffs {
                writeln!(
                    out,
                    "  Catalyst {} [{}]: Hit {:+}% | Miss -{}% | EV {:+}% | Skew {}x | Max Wt {}%",
                    payoff.catalyst_id,
                    payoff.program_name.as_deref().unwrap_or("Lead"),
                    payoff.hit_upside_pct.unwrap_or(Decimal::ZERO),
                    payoff.miss_downside_pct.unwrap_or(Decimal::ZERO),
                    payoff.expected_value_pct.unwrap_or(Decimal::ZERO),
                    payoff.up_down_skew.unwrap_or(Decimal::ZERO),
                    payoff.recommended_max_weight_pct.unwrap_or(Decimal::ZERO),
                )?;
            }
            Ok(())
        }
        ResearchCommand::MoaExposure {
            portfolio: portfolio_name,
            json: as_json,
        } => {
            let portfolio = resolve_portfolio(store, &portfolio_name)?;
            let today = Utc::now().date_naive();
            let report = build_portfolio_moa_exposure(store, portfolio.id(), today)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if as_json {
                output.write_json(out, &report)?;
                return Ok(());
            }
            writeln!(out, "Portfolio MoA Exposure — {}", portfolio.name())?;
            writeln!(
                out,
                "  Total NAV: {} USD | Biotech NAV: {} USD ({}%) | N_eff: {} (of {} biotech)",
                format_compact(report.total_nav_usd),
                format_compact(report.biotech_nav_usd),
                report.biotech_nav_pct,
                report.effective_independent_bets,
                report.nominal_biotech_count,
            )?;
            if !report.by_target.is_empty() {
                writeln!(out, "  Top Targets:")?;
                for b in report.by_target.iter().take(8) {
                    writeln!(
                        out,
                        "    {:12} {:>6}% NAV ({})",
                        b.key,
                        b.nav_pct,
                        b.tickers.join(", ")
                    )?;
                }
            }
            writeln!(
                out,
                "  Catalyst Windows: 30d={}% direct / {}% rival | 90d={}% / {}% | 180d={}% / {}%",
                report.catalyst_windows.days_30.direct_nav_pct,
                report.catalyst_windows.days_30.indirect_rival_nav_pct,
                report.catalyst_windows.days_90.direct_nav_pct,
                report.catalyst_windows.days_90.indirect_rival_nav_pct,
                report.catalyst_windows.days_180.direct_nav_pct,
                report.catalyst_windows.days_180.indirect_rival_nav_pct,
            )?;
            Ok(())
        }
        ResearchCommand::Forensics {
            ticker,
            exchange,
            summary: summary_mode,
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let today = Utc::now().date_naive();
            let report = build_asset_forensics(store, asset.id(), today)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if as_json {
                if summary_mode {
                    let slim = json!({
                        "ticker": asset.ticker().as_str(),
                        "distress_level": report.distress_level.map(|l| l.as_str()),
                        "cluster_count": report.clusters.len(),
                        "clusters": report.clusters.iter().map(|c| &c.title).collect::<Vec<_>>(),
                        "material_8k_count": report.recent_material_8k_items.len(),
                    });
                    output.write_json(out, &slim)?;
                } else {
                    output.write_json(out, &report)?;
                }
                return Ok(());
            }
            if output.compact || summary_mode {
                let cluster_titles: Vec<&str> =
                    report.clusters.iter().map(|c| c.title.as_str()).collect();
                writeln!(
                    out,
                    "{}\tdistress={}\tclusters={}\tmaterial_8k={}\ttitles={}",
                    asset.ticker(),
                    report.distress_level.map(|l| l.as_str()).unwrap_or("none"),
                    report.clusters.len(),
                    report.recent_material_8k_items.len(),
                    if cluster_titles.is_empty() {
                        "—".into()
                    } else {
                        cluster_titles.join("; ")
                    }
                )?;
                return Ok(());
            }
            writeln!(
                out,
                "Operational Forensics — {} ({})",
                asset.ticker(),
                asset.name()
            )?;
            writeln!(
                out,
                "  Distress Level: {}",
                report.distress_level.map(|l| l.as_str()).unwrap_or("none")
            )?;
            if report.clusters.is_empty() {
                writeln!(
                    out,
                    "  No 120-day operational convergence clusters detected."
                )?;
            } else {
                for c in &report.clusters {
                    writeln!(
                        out,
                        "  [{}] {} ({}..{}): {}",
                        c.severity.as_str().to_uppercase(),
                        c.title,
                        c.window_start,
                        c.window_end,
                        c.summary
                    )?;
                }
            }
            if !report.recent_material_8k_items.is_empty() {
                writeln!(out, "  Recent Material 8-K Items:")?;
                for item in report.recent_material_8k_items.iter().take(10) {
                    writeln!(
                        out,
                        "    {} | Item {} — {}",
                        item.filing_date, item.item_code, item.item_label
                    )?;
                }
            }
            Ok(())
        }
        ResearchCommand::TargetsRadar { ta, json: as_json } => {
            let ta_filter = ta
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
                .map(|raw| {
                    TherapeuticArea::from_str(raw).map_err(|_| {
                        CliError::InvalidInput(format!("invalid therapeutic area '{raw}'"))
                    })
                })
                .transpose()?;
            let radar = build_offline_targets_radar(store, ta_filter)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if as_json {
                output.write_json(out, &radar)?;
                return Ok(());
            }
            if radar.points.is_empty() {
                writeln!(out, "No tracked biological targets found.")?;
                return Ok(());
            }
            writeln!(
                out,
                "{:<10} {:>6} {:>7} {:>7} {:>6} {:<26} {:<6} TICKERS",
                "TARGET", "BIO", "CROWD", "WSPACE", "UNLOCK", "ARCHETYPE", "DIR"
            )?;
            writeln!(out, "{}", "-".repeat(88))?;
            for p in &radar.points {
                let dir_tag = if p.directionality_warning.is_some() {
                    "UNVER"
                } else {
                    "OK"
                };
                writeln!(
                    out,
                    "{:<10} {:>6} {:>7} {:>7} {:>6} {:<26} {:<6} {}",
                    p.hgnc_symbol,
                    p.causal_biology_score,
                    p.crowding_score,
                    p.white_space_score,
                    p.modality_unlock_score,
                    p.archetype.label(),
                    dir_tag,
                    p.linked_tickers.join(",")
                )?;
            }
            Ok(())
        }
        ResearchCommand::CrossExam {
            early_nct,
            pivotal_nct,
            json: as_json,
        } => {
            let early = find_tracked_trial_by_nct(store, &early_nct)?;
            let pivotal = find_tracked_trial_by_nct(store, &pivotal_nct)?;
            let result = cross_examine_protocols(&early, &pivotal, Utc::now());
            if as_json {
                output.write_json(out, &result)?;
                return Ok(());
            }
            writeln!(
                out,
                "Protocol Cross-Exam: {} ({}) -> {} ({})",
                result.early.nct_id,
                result.early.phase,
                result.pivotal.nct_id,
                result.pivotal.phase
            )?;
            writeln!(
                out,
                "  Translation Risk: {}/100 ({})",
                result.translation_risk_score,
                result.risk_tier.as_str().to_uppercase()
            )?;
            writeln!(out, "  {}", result.summary)?;
            if !result.flags.is_empty() {
                writeln!(out, "  Drift Flags:")?;
                for f in &result.flags {
                    writeln!(
                        out,
                        "    [{}] {} — {}",
                        f.severity.as_str().to_uppercase(),
                        f.title,
                        f.detail
                    )?;
                }
            }
            writeln!(
                out,
                "  {:<20} {:<24} {:<24} SHIFT",
                "DIMENSION", "EARLY", "PIVOTAL"
            )?;
            writeln!(out, "  {}", "-".repeat(84))?;
            for d in &result.predicate_diffs {
                writeln!(
                    out,
                    "  {:<20} {:<24} {:<24} {}",
                    d.dimension, d.early_value, d.pivotal_value, d.shift_label
                )?;
            }
            Ok(())
        }
        ResearchCommand::Safety {
            nct_id,
            json: as_json,
        } => {
            let trial = find_tracked_trial_by_nct(store, &nct_id)?;
            let report = build_offline_trial_safety_forensics(store, trial.id)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if as_json {
                output.write_json(out, &report)?;
                return Ok(());
            }
            writeln!(
                out,
                "Trial Safety Forensics — {} (Risk: {})",
                report.nct_id,
                report.overall_risk_tier.as_str().to_uppercase()
            )?;
            writeln!(out, "  {}", report.summary)?;
            if !report.arms.is_empty() {
                writeln!(
                    out,
                    "  {:<24} {:>5} {:>7} {:>7} {:>7} {:>8}",
                    "ARM", "N", "SAE%", "AE%", "LOE%", "EFF"
                )?;
                writeln!(out, "  {}", "-".repeat(66))?;
                for arm in &report.arms {
                    writeln!(
                        out,
                        "  {:<24} {:>5} {:>7} {:>7} {:>7} {:>8}",
                        arm.arm_name,
                        arm.started_n
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "-".into()),
                        arm.sae_rate_pct
                            .map(|v| format!("{v}%"))
                            .unwrap_or_else(|| "-".into()),
                        arm.ae_dropout_pct
                            .map(|v| format!("{v}%"))
                            .unwrap_or_else(|| "-".into()),
                        arm.loe_dropout_pct
                            .map(|v| format!("{v}%"))
                            .unwrap_or_else(|| "-".into()),
                        arm.efficacy_value
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "-".into()),
                    )?;
                }
            }
            if !report.flags.is_empty() {
                writeln!(out, "  Flags:")?;
                for f in &report.flags {
                    writeln!(
                        out,
                        "    [{}] {}",
                        f.severity.as_str().to_uppercase(),
                        f.title
                    )?;
                }
            }
            if !report.control_stress_tests.is_empty() {
                writeln!(out, "  Curated Control Stress Tests:")?;
                for st in &report.control_stress_tests {
                    writeln!(out, "    {}", st.summary)?;
                }
            }
            Ok(())
        }
        ResearchCommand::Conviction {
            ticker,
            exchange,
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let programs = store.list_drug_programs(asset.id())?;
            let mut trees = Vec::new();
            for prog in &programs {
                let tree = build_offline_program_conviction_tree(store, prog.id)
                    .map_err(|e| CliError::InvalidInput(e.to_string()))?;
                trees.push((prog.name.clone(), tree));
            }
            if as_json {
                let payload: Vec<_> = trees
                    .into_iter()
                    .map(|(name, tree)| json!({ "program_name": name, "conviction_tree": tree }))
                    .collect();
                output.write_json(out, &payload)?;
                return Ok(());
            }
            if trees.is_empty() {
                writeln!(out, "No drug programs tracked for {}.", asset.ticker())?;
                return Ok(());
            }
            writeln!(out, "4-Factor Causal Conviction — {}", asset.ticker())?;
            for (name, tree) in &trees {
                writeln!(
                    out,
                    "  {} — Composite {}% (Evidence {}%, Manual {}) | Bottleneck: {}",
                    name,
                    tree.composite_pos_pct,
                    tree.evidence_pos_pct,
                    tree.manual_pos_pct
                        .map(|m| format!("{m}%"))
                        .unwrap_or_else(|| "-".into()),
                    tree.top_bottleneck.label(),
                )?;
                for f in &tree.factors {
                    let marker = if f.is_top_bottleneck { "*" } else { " " };
                    writeln!(
                        out,
                        "   {marker} {:<26} {:>5}%  sens={}",
                        f.label, f.probability_pct, f.bottleneck_rnpv_sensitivity
                    )?;
                }
            }
            Ok(())
        }
        ResearchCommand::Calibration { json: as_json } => {
            let scorecard = build_offline_calibration_scorecard(store)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if as_json {
                output.write_json(out, &scorecard)?;
                return Ok(());
            }
            writeln!(
                out,
                "Brier Calibration Scorecard ({} / {} resolved — {})",
                scorecard.total_resolved,
                scorecard.min_required_n,
                if scorecard.is_unlocked {
                    "UNLOCKED"
                } else {
                    "GATED"
                }
            )?;
            writeln!(
                out,
                "  {:<26} {:>4} {:>8} {:>8} {:>8}",
                "BUCKET", "N", "MANUAL", "EVIDENCE", "SKILL"
            )?;
            writeln!(out, "  {}", "-".repeat(60))?;
            for b in &scorecard.buckets {
                writeln!(
                    out,
                    "  {:<26} {:>4} {:>8} {:>8} {:>8}",
                    b.label,
                    b.resolved_count,
                    b.manual_brier
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".into()),
                    b.evidence_brier
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".into()),
                    b.skill_delta
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".into()),
                )?;
            }
            Ok(())
        }
        ResearchCommand::PkPd {
            ticker,
            exchange,
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let programs = store.list_drug_programs(asset.id())?;
            let mut rows = Vec::new();
            for prog in &programs {
                let pk_pd = build_offline_program_pk_pd(store, prog.id)
                    .map_err(|e| CliError::InvalidInput(e.to_string()))?;
                rows.push((prog.name.clone(), pk_pd));
            }
            if as_json {
                let payload: Vec<_> = rows
                    .into_iter()
                    .map(|(name, pk_pd)| json!({ "program_name": name, "pk_pd": pk_pd }))
                    .collect();
                output.write_json(out, &payload)?;
                return Ok(());
            }
            if rows.is_empty() {
                writeln!(out, "No drug programs tracked for {}.", asset.ticker())?;
                return Ok(());
            }
            writeln!(out, "PK/PD Unbound Coverage — {}", asset.ticker())?;
            writeln!(
                out,
                "  {:<24} {:>10} {:>8} {:>8} {:>6} {:<16}",
                "PROGRAM", "CMIN,U(nM)", "U/IC50", "U/IC90", "P/T", "TIER"
            )?;
            writeln!(out, "  {}", "-".repeat(78))?;
            for (name, p) in &rows {
                writeln!(
                    out,
                    "  {:<24} {:>10} {:>8} {:>8} {:>6} {:<16}",
                    name,
                    p.cmin_unbound_nm
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".into()),
                    p.cmin_u_over_ic50
                        .map(|v| format!("{v}x"))
                        .unwrap_or_else(|| "-".into()),
                    p.cmin_u_over_ic90
                        .map(|v| format!("{v}x"))
                        .unwrap_or_else(|| "-".into()),
                    p.peak_trough_ratio
                        .map(|v| format!("{v}x"))
                        .unwrap_or_else(|| "-".into()),
                    p.coverage_tier.label(),
                )?;
            }
            Ok(())
        }
        ResearchCommand::Filings {
            ticker,
            exchange,
            accession,
            doc_role,
            latest,
            search,
            signals: show_signals,
            body_only,
            highlights,
            summary,
            max_chars,
            limit,
            json: as_json,
        } => handle_research_filings(
            store,
            &ticker,
            exchange.as_deref(),
            accession.as_deref(),
            doc_role.as_deref(),
            latest,
            search.as_deref(),
            show_signals,
            body_only,
            highlights,
            summary,
            max_chars,
            limit,
            as_json,
            output,
            out,
        ),
        ResearchCommand::Scorecard {
            ticker,
            exchange,
            summary,
            json: as_json,
        } => handle_research_scorecard(
            store,
            &ticker,
            exchange.as_deref(),
            summary,
            as_json,
            output,
            out,
        ),
        ResearchCommand::Brief {
            ticker,
            exchange,
            sync,
            limit,
            summary,
            json: as_json,
        } => {
            handle_research_brief(
                store,
                provider,
                services,
                &ticker,
                exchange.as_deref(),
                sync,
                limit,
                summary,
                as_json,
                output,
                out,
            )
            .await
        }
        ResearchCommand::Discover {
            feed,
            window,
            public_only,
            sync,
            include_hidden,
            limit,
            summary,
            json: as_json,
        } => {
            handle_research_discover(
                store,
                services,
                &feed,
                window.as_deref(),
                public_only,
                sync,
                include_hidden,
                limit,
                summary,
                as_json,
                output,
                out,
            )
            .await
        }
        ResearchCommand::QuickScreen {
            tickers,
            exchange,
            watchlist,
            offline,
            summary,
            json: as_json,
        } => {
            handle_quick_screen(
                store,
                provider,
                services,
                tickers,
                exchange.as_deref(),
                watchlist,
                offline,
                summary,
                as_json,
                output,
                out,
            )
            .await
        }
    }
}

fn handle_research_scorecard<W: Write>(
    store: &Store,
    ticker: &str,
    exchange: Option<&str>,
    summary: bool,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let asset = require_existing_asset(store, ticker, exchange)?;
    let today = Utc::now().date_naive();
    let sc = build_asset_scorecard(store, asset.id(), today, None)
        .map_err(|e| CliError::InvalidInput(e.to_string()))?;

    if as_json {
        if summary {
            let slim = json!({
                "ticker": sc.ticker,
                "overall_grade": sc.overall_grade,
                "overall_score_pct": sc.overall_score_pct.map(|s| s.to_string()),
                "pass_count": sc.pass_count,
                "watch_count": sc.watch_count,
                "fail_count": sc.fail_count,
                "needs_data_count": sc.needs_data_count,
                "summary_verdict": sc.summary_verdict,
                "ipo_status": sc.ipo_status,
                "rules": sc.rules.iter().map(|r| json!({
                    "rule_number": r.rule_number,
                    "title": r.title,
                    "status": r.effective_status.label(),
                    "flags": r.flags,
                })).collect::<Vec<_>>(),
            });
            output.write_json(out, &slim)?;
        } else {
            output.write_json(out, &sc)?;
        }
        return Ok(());
    }

    let score_str = sc
        .overall_score_pct
        .map(|s| format!("{s}%"))
        .unwrap_or_else(|| "—".to_string());
    if output.compact {
        let rows: Vec<Vec<String>> = sc
            .rules
            .iter()
            .map(|r| {
                let status_label = if r.is_overridden {
                    format!("{}*", r.effective_status.label())
                } else {
                    r.effective_status.label().to_string()
                };
                vec![
                    format!("R{}", r.rule_number),
                    r.title.clone(),
                    status_label,
                    if summary {
                        r.flags.join(",")
                    } else {
                        r.evidence.clone()
                    },
                ]
            })
            .collect();
        let ipo_tag = sc
            .ipo_status
            .as_ref()
            .map(|s| format!("\tipo={}", s.label))
            .unwrap_or_default();
        writeln!(
            out,
            "{}\tgrade={}\tscore={score_str}\tpass={}\twatch={}\tfail={}\tverdict={}{ipo_tag}",
            sc.ticker,
            sc.overall_grade,
            sc.pass_count,
            sc.watch_count,
            sc.fail_count,
            sc.summary_verdict
        )?;
        if !summary {
            write!(
                out,
                "{}",
                render_tsv(&["RULE", "TITLE", "STATUS", "EVIDENCE"], &rows)
            )?;
        }
        return Ok(());
    }

    let ipo_header = sc
        .ipo_status
        .as_ref()
        .map(|s| format!("  [{}]", s.label))
        .unwrap_or_default();
    writeln!(
        out,
        "7-Rule Biotech Scorecard — {}  [Grade {} · {} · {}]{ipo_header}",
        sc.ticker, sc.overall_grade, score_str, sc.summary_verdict
    )?;
    if summary {
        return Ok(());
    }
    writeln!(
        out,
        "{:<3} {:<34} {:<6} {:<11} EVIDENCE / FLAGS",
        "#", "RULE", "MODE", "STATUS"
    )?;
    writeln!(out, "{}", "-".repeat(108))?;
    for r in &sc.rules {
        let mode = match r.automation {
            crate::domain::scorecard::RuleAutomation::Auto => "AUTO",
            crate::domain::scorecard::RuleAutomation::SemiAuto => "SEMI",
            crate::domain::scorecard::RuleAutomation::Qualitative => "QUAL",
        };
        let status_label = if r.is_overridden {
            format!("{}*", r.effective_status.label())
        } else {
            r.effective_status.label().to_string()
        };
        let flags_str = if r.flags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", r.flags.join(", "))
        };
        writeln!(
            out,
            "{:<3} {:<34} {:<6} {:<11} {}{}",
            r.rule_number, r.title, mode, status_label, r.evidence, flags_str
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn handle_research_discover<W: Write>(
    store: &Store,
    research: &ResearchServices,
    feed: &str,
    window: Option<&str>,
    public_only: bool,
    sync: bool,
    include_hidden: bool,
    limit: usize,
    summary: bool,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let feed_filter = {
        let trimmed = feed.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("all") {
            None
        } else {
            Some(DiscoveryFeedKind::from_str(trimmed).map_err(CliError::InvalidInput)?)
        }
    };
    let window_days = window
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        .map(parse_discovery_window_days)
        .transpose()
        .map_err(CliError::InvalidInput)?;

    let today = Utc::now().date_naive();

    if sync {
        let since_13dg = today - Duration::days(90);
        let specialist_funds: Vec<_> = store
            .list_tracked_funds()?
            .into_iter()
            .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
            .collect();

        let now = Utc::now();
        let ua_opt = resolve_cli_sec_user_agent(store);
        if let Some(ref ua) = ua_opt {
            let dir_updated = store.sec_company_directory_updated_at()?;
            match ensure_sec_company_directory_fresh(research.filings.as_ref(), dir_updated, ua)
                .await
            {
                Ok(Some(rows)) => {
                    if let Err(e) = store.replace_sec_company_directory(&rows, now) {
                        eprintln!("warning: SEC company directory cache write failed: {e}");
                    }
                }
                Ok(None) => {}
                Err(e) => eprintln!("warning: SEC company directory sync failed: {e}"),
            }
        }

        let mut lookup = NameTickerLookup::from_store(store)?;
        if let Some(ref ua) = ua_opt {
            let mut fetched_13dg = Vec::new();
            for fund in &specialist_funds {
                let known = store.cached_discovery_13dg_accessions(fund.id)?;
                match research
                    .institutional_holdings
                    .fetch_fund_beneficial_ownership_filings(fund, since_13dg, &known, ua)
                    .await
                {
                    Ok(mut rows) => {
                        for r in &mut rows {
                            if r.ticker.is_none() {
                                r.ticker = lookup.resolve_full(
                                    r.subject_cik.as_deref(),
                                    r.cusip.as_deref(),
                                    &r.subject_company,
                                );
                            }
                        }
                        fetched_13dg.extend(rows);
                    }
                    Err(e) => eprintln!("warning: {} 13D/13G sync failed: {e}", fund.short_name),
                }
            }
            let unmapped_cusips: Vec<String> = {
                let mut set = HashSet::new();
                for r in &fetched_13dg {
                    if r.ticker.is_none()
                        && let Some(ref c) = r.cusip
                    {
                        set.insert(c.to_ascii_uppercase());
                    }
                }
                set.into_iter().collect()
            };
            if !unmapped_cusips.is_empty() {
                let openfigi_key = store
                    .get_setting("openfigi_api_key")
                    .ok()
                    .flatten()
                    .or_else(|| std::env::var("TOME_OPENFIGI_API_KEY").ok())
                    .filter(|s| !s.trim().is_empty());
                if let Ok(mappings) = research
                    .institutional_holdings
                    .resolve_cusips(&unmapped_cusips, openfigi_key.as_deref())
                    .await
                    && !mappings.is_empty()
                {
                    let _ = store.upsert_cusip_mappings(&mappings, true);
                    lookup = NameTickerLookup::from_store(store)?;
                    for r in &mut fetched_13dg {
                        if r.ticker.is_none() {
                            r.ticker = lookup.resolve_full(
                                r.subject_cik.as_deref(),
                                r.cusip.as_deref(),
                                &r.subject_company,
                            );
                        }
                    }
                }
            }
            if !fetched_13dg.is_empty() {
                store.upsert_discovery_13dg_batch(&fetched_13dg)?;
            }
        } else if !specialist_funds.is_empty() {
            eprintln!("warning: SEC User-Agent not configured; skipping 13D/13G sync");
        }

        match research
            .clinical_trials
            .search_trial_inflections(today, 40)
            .await
        {
            Ok(hits) => {
                let inflections: Vec<_> = hits
                    .iter()
                    .filter_map(|h| {
                        let ticker = lookup.resolve(None, &h.sponsor);
                        trial_hit_to_inflection(h, ticker, today, now)
                    })
                    .collect();
                store.replace_discovery_trial_inflections(&inflections)?;
            }
            Err(e) => eprintln!("warning: ClinicalTrials.gov inflection sync failed: {e}"),
        }

        match research
            .press_releases
            .fetch_upcoming_pdufa_events(today)
            .await
        {
            Ok(mut events) => {
                for ev in &mut events {
                    if ev.ticker.is_none() {
                        ev.ticker = lookup.resolve(None, &ev.company_name);
                    }
                }
                if !events.is_empty() {
                    store.upsert_discovery_pdufa_batch(&events)?;
                }
            }
            Err(e) => eprintln!("warning: FDA PDUFA wire sync failed: {e}"),
        }
    }

    let mut resp = build_discovery_radar_from_store(
        store,
        today,
        DiscoveryRadarQueryOptions {
            feed_filter,
            window_days,
            public_only,
            include_hidden,
        },
    )
    .map_err(|e| CliError::InvalidInput(e.to_string()))?;
    if limit > 0 && resp.candidates.len() > limit {
        resp.candidates.truncate(limit);
    }

    if as_json {
        if summary {
            let slim = json!({
                "as_of": resp.as_of,
                "counts": resp.counts,
                "candidates": resp.candidates.iter().map(|c| json!({
                    "ticker": c.ticker,
                    "name": c.name,
                    "score": c.signal_score,
                    "pcd": c.nearest_catalyst_date,
                    "feeds": c.feeds.iter().map(|f| f.label()).collect::<Vec<_>>(),
                    "summary": c.headline,
                    "held": c.is_held,
                    "in_watchlist": c.in_watchlist,
                    "grade": c.scorecard.as_ref().map(|s| &s.overall_grade),
                    "ipo_status": c.ipo_status,
                })).collect::<Vec<_>>(),
            });
            output.write_json(out, &slim)?;
        } else {
            let mut val =
                serde_json::to_value(&resp).map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if let Some(arr) = val.get_mut("candidates").and_then(|v| v.as_array_mut()) {
                for (item, cand) in arr.iter_mut().zip(resp.candidates.iter()) {
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("score".into(), json!(cand.signal_score));
                        obj.insert("pcd".into(), json!(cand.nearest_catalyst_date));
                        obj.insert("summary".into(), json!(cand.headline));
                    }
                }
            }
            output.write_json(out, &val)?;
        }
        return Ok(());
    }

    if output.compact {
        let tsv_rows: Vec<Vec<String>> = resp
            .candidates
            .iter()
            .map(|c| {
                let sym = c.ticker.as_deref().unwrap_or("—").to_string();
                let pcd_s = c
                    .nearest_catalyst_date
                    .map(|d| d.to_string())
                    .unwrap_or_else(|| "—".to_string());
                let feeds = c
                    .feeds
                    .iter()
                    .map(|f| f.label())
                    .collect::<Vec<_>>()
                    .join(",");
                let state_str = if c.is_held {
                    "HELD"
                } else if c.in_watchlist {
                    "WATCHLIST"
                } else if c.hidden_state.is_some() {
                    "HIDDEN"
                } else {
                    "NEW"
                };
                let sc_str = c
                    .scorecard
                    .as_ref()
                    .map(|s| {
                        format!(
                            "{}({}P/{}W/{}F)",
                            s.overall_grade, s.pass_count, s.watch_count, s.fail_count
                        )
                    })
                    .unwrap_or_else(|| "—".to_string());
                let signal = match c.ipo_status.as_ref() {
                    Some(ipo) => format!("[{}] {}", ipo.label, c.headline),
                    None => c.headline.clone(),
                };
                vec![
                    sym,
                    c.signal_score.to_string(),
                    pcd_s,
                    feeds,
                    state_str.to_string(),
                    sc_str,
                    signal,
                ]
            })
            .collect();
        write!(
            out,
            "{}",
            render_tsv(
                &[
                    "TICKER",
                    "SCORE",
                    "PCD",
                    "FEEDS",
                    "STATE",
                    "SCORECARD",
                    "SIGNAL"
                ],
                &tsv_rows
            )
        )?;
        return Ok(());
    }

    writeln!(
        out,
        "Opportunity Discovery Radar ({}) — {} candidates (13F: {}, 13D/G: {}, Trials: {}, PDUFA: {}, Disloc: {}, Hidden: {})",
        resp.as_of,
        resp.counts.total,
        resp.counts.conviction_cluster,
        resp.counts.schedule_13dg,
        resp.counts.trial_inflection,
        resp.counts.fda_pdufa,
        resp.counts.specialist_dislocation,
        resp.counts.hidden_count,
    )?;
    if resp.candidates.is_empty() {
        writeln!(out, "No discovery candidates found matching criteria.")?;
        return Ok(());
    }

    writeln!(
        out,
        "{:<8} {:<5} {:<26} {:<10} {:<10} SIGNAL",
        "TICKER", "SCORE", "FEEDS", "STATE", "7-RULE"
    )?;
    writeln!(out, "{}", "-".repeat(118))?;
    for c in &resp.candidates {
        let sym = c.ticker.as_deref().unwrap_or("—");
        let feeds = c
            .feeds
            .iter()
            .map(|f| f.label())
            .collect::<Vec<_>>()
            .join(", ");
        let state_str = if c.is_held {
            "HELD"
        } else if c.in_watchlist {
            "WATCHLIST"
        } else if c.hidden_state.is_some() {
            "HIDDEN"
        } else {
            "NEW"
        };
        let sc_str = c
            .scorecard
            .as_ref()
            .map(|s| {
                format!(
                    "{} ({}P/{}W/{}F)",
                    s.overall_grade, s.pass_count, s.watch_count, s.fail_count
                )
            })
            .unwrap_or_else(|| "—".to_string());
        let signal = match c.ipo_status.as_ref() {
            Some(ipo) => format!("[{}] {}", ipo.label, c.headline),
            None => c.headline.clone(),
        };
        writeln!(
            out,
            "{:<8} {:<5} {:<26} {:<10} {:<10} {}",
            sym, c.signal_score, feeds, state_str, sc_str, signal
        )?;
    }
    Ok(())
}

fn resolve_cli_sec_user_agent(store: &Store) -> Option<String> {
    if let Ok(env_val) = std::env::var(ENV_SEC_USER_AGENT) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    store
        .get_setting(KEY_SEC_USER_AGENT)
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[derive(Serialize)]
struct CliFilingDocRecord {
    #[serde(flatten)]
    document: SecFilingDocument,
    filing_date: Option<chrono::NaiveDate>,
    form_type: Option<String>,
    signals: ExtractedFilingSignals,
    readout_draft: FilingReadoutDraft,
}

#[allow(clippy::too_many_arguments)]
fn handle_research_filings<W: Write>(
    store: &Store,
    ticker: &str,
    exchange: Option<&str>,
    accession: Option<&str>,
    doc_role: Option<&str>,
    latest: bool,
    search: Option<&str>,
    show_signals: bool,
    body_only: bool,
    highlights: bool,
    summary: bool,
    max_chars: usize,
    limit: usize,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let asset = require_existing_asset(store, ticker, exchange)?;
    let metas = store.list_sec_filing_document_metas(asset.id())?;
    let meta_map: HashMap<(String, String), _> = metas
        .into_iter()
        .map(|m| ((m.accession_number.clone(), m.doc_role.clone()), m))
        .collect();
    let has_filter = accession.is_some()
        || doc_role.is_some()
        || search.map(str::trim).is_some_and(|s| !s.is_empty());
    let fetch_limit = if has_filter {
        None
    } else {
        Some(limit.clamp(1, 500))
    };
    let docs = store.list_sec_filing_documents_for_asset(asset.id(), fetch_limit)?;

    if docs.is_empty() {
        if as_json {
            writeln!(out, "[]")?;
        } else {
            writeln!(
                out,
                "No cached 8-K / 6-K or Exhibit 99 documents for {}. Run `tome research sync {} --filings-only` first.",
                asset.ticker(),
                asset.ticker()
            )?;
        }
        return Ok(());
    }

    // Search mode
    if let Some(raw_query) = search.map(str::trim).filter(|s| !s.is_empty()) {
        let q = raw_query.to_ascii_lowercase();
        let matches: Vec<&SecFilingDocument> = docs
            .iter()
            .filter(|d| {
                d.plain_text.to_ascii_lowercase().contains(&q)
                    || d.excerpt.to_ascii_lowercase().contains(&q)
                    || d.accession_number.to_ascii_lowercase().contains(&q)
            })
            .take(limit.max(1))
            .collect();

        if as_json {
            let payload: Vec<serde_json::Value> = matches
                .into_iter()
                .map(|d| to_cli_doc_json(d, &meta_map, body_only, highlights, summary, max_chars))
                .collect();
            output.write_json(out, &payload)?;
            return Ok(());
        }

        if matches.is_empty() {
            writeln!(
                out,
                "No cached filing documents for {} matched '{raw_query}'.",
                asset.ticker()
            )?;
            return Ok(());
        }

        writeln!(
            out,
            "Cached SEC Documents Matching '{raw_query}' — {} ({} hit(s))",
            asset.ticker(),
            matches.len()
        )?;
        for doc in matches {
            let meta = meta_map.get(&(doc.accession_number.clone(), doc.doc_role.clone()));
            let fdate = meta
                .and_then(|m| m.filing_date)
                .map(|d| d.to_string())
                .unwrap_or_else(|| "?".into());
            writeln!(
                out,
                "\n[{fdate}] {} {} ({}) — {} chars",
                doc.doc_type, doc.accession_number, doc.doc_role, doc.char_count
            )?;
            let mut shown = 0usize;
            for line in doc.plain_text.lines() {
                if line.to_ascii_lowercase().contains(&q) {
                    writeln!(out, "  > {line}")?;
                    shown += 1;
                    if shown >= 5 {
                        break;
                    }
                }
            }
        }
        return Ok(());
    }

    // Read mode (--accession or --latest)
    if accession.is_some() || latest {
        let role_filter = doc_role.map(|r| r.trim().to_ascii_lowercase());
        let selected: Vec<&SecFilingDocument> = if let Some(acc_q) = accession {
            let needle = acc_q.trim().to_ascii_lowercase();
            let by_acc: Vec<&SecFilingDocument> = docs
                .iter()
                .filter(|d| {
                    let a = d.accession_number.to_ascii_lowercase();
                    a == needle || a.starts_with(&needle) || a.ends_with(&needle)
                })
                .filter(|d| {
                    role_filter
                        .as_deref()
                        .is_none_or(|r| d.doc_role.to_ascii_lowercase() == r)
                })
                .collect();
            if by_acc.is_empty() {
                return Err(CliError::InvalidInput(format!(
                    "no cached document found matching accession '{acc_q}' for {}",
                    asset.ticker()
                )));
            }
            by_acc
        } else {
            let filtered: Vec<&SecFilingDocument> = docs
                .iter()
                .filter(|d| {
                    role_filter
                        .as_deref()
                        .is_none_or(|r| d.doc_role.to_ascii_lowercase() == r)
                })
                .collect();
            match filtered.into_iter().next() {
                Some(first) => vec![first],
                None => {
                    return Err(CliError::InvalidInput(format!(
                        "no cached document matching requested --doc-role for {}",
                        asset.ticker()
                    )));
                }
            }
        };

        if as_json {
            let payload: Vec<serde_json::Value> = selected
                .into_iter()
                .map(|d| to_cli_doc_json(d, &meta_map, body_only, highlights, summary, max_chars))
                .collect();
            output.write_json(out, &payload)?;
            return Ok(());
        }

        for (idx, doc) in selected.into_iter().enumerate() {
            if idx > 0 {
                writeln!(out, "\n{}", "=".repeat(80))?;
            }
            let meta = meta_map.get(&(doc.accession_number.clone(), doc.doc_role.clone()));
            let fdate = meta
                .and_then(|m| m.filing_date)
                .map(|d| d.to_string())
                .unwrap_or_else(|| "?".into());
            let form = meta
                .and_then(|m| m.form_type.as_deref())
                .unwrap_or(&doc.doc_type);
            let mode_tag = if highlights {
                " [highlights]"
            } else if body_only {
                " [body-only]"
            } else {
                ""
            };
            writeln!(
                out,
                "{} | {form} | {} ({}) | {} | {} chars{mode_tag}",
                asset.ticker(),
                doc.doc_type,
                doc.doc_role,
                fdate,
                doc.char_count
            )?;
            if !output.compact {
                writeln!(
                    out,
                    "Accession: {}  File: {}",
                    doc.accession_number, doc.filename
                )?;
                writeln!(out, "URL: {}", doc.sec_url)?;
            }

            let sig = extract_filing_signals_with_context(&FilingTextContext {
                plain_text: &doc.plain_text,
                filing_date: meta.and_then(|m| m.filing_date),
                form_type: meta
                    .and_then(|m| m.form_type.as_deref())
                    .or(Some(doc.doc_type.as_str())),
                accession_number: Some(doc.accession_number.as_str()),
                doc_role: &doc.doc_role,
            });
            let has_any_signal = !sig.nct_ids.is_empty()
                || !sig.p_values.is_empty()
                || !sig.hazard_ratios.is_empty()
                || !sig.pdufa_mentions.is_empty()
                || !sig.cash_guidance_mentions.is_empty()
                || !sig.financing_events.is_empty()
                || sig.share_structure.is_some()
                || !sig.deal_economics_mentions.is_empty();
            if show_signals || has_any_signal {
                write_filing_signals_summary(out, &sig)?;
            }
            if show_signals {
                let draft = build_readout_draft(
                    doc,
                    meta.and_then(|m| m.filing_date),
                    meta.and_then(|m| m.form_type.as_deref()),
                );
                writeln!(
                    out,
                    "Readout Draft: trial={} | endpoint_type={} | pop={} | met={:?} | p={:?} | hr={:?}",
                    draft.suggested_nct_id.as_deref().unwrap_or("—"),
                    draft.endpoint_type,
                    draft.analysis_population,
                    draft.primary_endpoint_met,
                    draft.p_value,
                    draft.hazard_ratio
                )?;
            }

            if summary {
                writeln!(out, "Excerpt: {}", doc.excerpt)?;
                continue;
            }

            if !output.compact {
                writeln!(out, "{}", "-".repeat(80))?;
            }
            let transformed =
                transform_filing_text(&doc.plain_text, body_only, highlights, max_chars);
            let total_transformed = transformed.chars().count();
            let text_out = if highlights || max_chars == 0 || total_transformed <= max_chars {
                transformed.as_str()
            } else {
                let cutoff = transformed
                    .char_indices()
                    .nth(max_chars)
                    .map(|(i, _)| i)
                    .unwrap_or(transformed.len());
                &transformed[..cutoff]
            };
            writeln!(out, "{text_out}")?;
            if !highlights && max_chars > 0 && total_transformed > max_chars {
                writeln!(
                    out,
                    "\n[... truncated at {max_chars} chars of {total_transformed}; pass --max-chars 0 for full text]",
                )?;
            }
        }
        return Ok(());
    }

    // Compact table mode (default)
    if as_json {
        let payload: Vec<serde_json::Value> = docs
            .iter()
            .take(limit.max(1))
            .map(|d| to_cli_doc_json(d, &meta_map, body_only, highlights, summary, max_chars))
            .collect();
        output.write_json(out, &payload)?;
        return Ok(());
    }

    if output.compact {
        let tsv_rows: Vec<Vec<String>> = docs
            .iter()
            .take(limit.max(1))
            .map(|doc| {
                let meta = meta_map.get(&(doc.accession_number.clone(), doc.doc_role.clone()));
                let fdate = meta
                    .and_then(|m| m.filing_date)
                    .map(|d| d.to_string())
                    .unwrap_or_else(|| "?".into());
                let excerpt: String = doc.excerpt.chars().take(90).collect();
                vec![
                    fdate,
                    doc.doc_type.clone(),
                    doc.doc_role.clone(),
                    doc.accession_number.clone(),
                    doc.char_count.to_string(),
                    excerpt,
                ]
            })
            .collect();
        write!(
            out,
            "{}",
            render_tsv(
                &["FILED", "TYPE", "ROLE", "ACCESSION", "CHARS", "EXCERPT"],
                &tsv_rows
            )
        )?;
        return Ok(());
    }

    writeln!(
        out,
        "Cached SEC 8-K / 6-K & Exhibit 99 Documents — {} ({} cached)",
        asset.ticker(),
        docs.len()
    )?;
    writeln!(
        out,
        "{:<10} {:<8} {:<8} {:<20} {:>7}  SIGNALS / EXCERPT",
        "FILED", "TYPE", "ROLE", "ACCESSION", "CHARS"
    )?;
    writeln!(out, "{}", "-".repeat(104))?;
    for doc in docs.iter().take(limit.max(1)) {
        let meta = meta_map.get(&(doc.accession_number.clone(), doc.doc_role.clone()));
        let fdate = meta
            .and_then(|m| m.filing_date)
            .map(|d| d.to_string())
            .unwrap_or_else(|| "?".into());
        let sig = extract_filing_signals(&doc.plain_text);
        let mut tags = Vec::new();
        if !sig.nct_ids.is_empty() {
            tags.push(sig.nct_ids.join(","));
        }
        if let Some(p) = sig.p_values.first() {
            tags.push(p.clone());
        }
        if let Some(hr) = sig.hazard_ratios.first() {
            tags.push(hr.clone());
        }
        for ev in &sig.financing_events {
            tags.push(format!("{} {}", ev.label, format_compact(ev.amount)));
        }
        if let Some(pfw) = sig
            .share_structure
            .as_ref()
            .and_then(|s| s.pre_funded_warrant_shares)
        {
            tags.push(format!("PFW {}", format_compact(pfw)));
        }
        if !sig.deal_economics_mentions.is_empty() && doc.doc_role == "business_summary" {
            tags.push(format!("{} deal terms", sig.deal_economics_mentions.len()));
        }
        let prefix = if tags.is_empty() {
            String::new()
        } else {
            format!("[{}] ", tags.join(" · "))
        };
        let excerpt: String = doc.excerpt.chars().take(68).collect();
        writeln!(
            out,
            "{:<10} {:<8} {:<8} {:<20} {:>7}  {}{}",
            fdate,
            doc.doc_type,
            doc.doc_role,
            doc.accession_number,
            doc.char_count,
            prefix,
            excerpt
        )?;
    }
    Ok(())
}

fn transform_filing_text(
    plain_text: &str,
    body_only: bool,
    highlights: bool,
    max_chars: usize,
) -> String {
    if highlights {
        extract_filing_highlights(plain_text, max_chars)
    } else if body_only {
        strip_filing_boilerplate(plain_text)
    } else {
        plain_text.to_string()
    }
}

fn to_cli_doc_json(
    doc: &SecFilingDocument,
    meta_map: &HashMap<(String, String), crate::domain::research::SecFilingDocumentMeta>,
    body_only: bool,
    highlights: bool,
    summary: bool,
    max_chars: usize,
) -> serde_json::Value {
    let meta = meta_map.get(&(doc.accession_number.clone(), doc.doc_role.clone()));
    let filing_date = meta.and_then(|m| m.filing_date);
    let form_type = meta.and_then(|m| m.form_type.clone());
    let signals = extract_filing_signals_with_context(&FilingTextContext {
        plain_text: &doc.plain_text,
        filing_date,
        form_type: form_type.as_deref().or(Some(doc.doc_type.as_str())),
        accession_number: Some(doc.accession_number.as_str()),
        doc_role: &doc.doc_role,
    });
    let readout_draft = build_readout_draft(doc, filing_date, form_type.as_deref());

    if summary {
        return json!({
            "accession_number": doc.accession_number,
            "doc_role": doc.doc_role,
            "doc_type": doc.doc_type,
            "filename": doc.filename,
            "filing_date": filing_date,
            "form_type": form_type,
            "char_count": doc.char_count,
            "excerpt": doc.excerpt,
            "sec_url": doc.sec_url,
            "signals": signals,
            "readout_draft": readout_draft,
        });
    }

    let mut doc_clone = doc.clone();
    if body_only || highlights {
        let mut trimmed = transform_filing_text(&doc.plain_text, body_only, highlights, max_chars);
        if body_only && max_chars > 0 && trimmed.chars().count() > max_chars {
            let cutoff = trimmed
                .char_indices()
                .nth(max_chars)
                .map(|(i, _)| i)
                .unwrap_or(trimmed.len());
            trimmed.truncate(cutoff);
        }
        doc_clone.char_count = trimmed.chars().count();
        doc_clone.plain_text = trimmed;
    }

    serde_json::to_value(CliFilingDocRecord {
        document: doc_clone,
        filing_date,
        form_type,
        signals,
        readout_draft,
    })
    .unwrap_or_else(|_| json!({}))
}

fn write_filing_signals_summary<W: Write>(
    out: &mut W,
    sig: &ExtractedFilingSignals,
) -> Result<(), CliError> {
    if !sig.nct_ids.is_empty() {
        writeln!(out, "Signals — NCT IDs   : {}", sig.nct_ids.join(", "))?;
    }
    if !sig.p_values.is_empty() {
        writeln!(out, "Signals — p-values  : {}", sig.p_values.join(", "))?;
    }
    if !sig.hazard_ratios.is_empty() {
        writeln!(
            out,
            "Signals — HRs       : {}",
            sig.hazard_ratios.join(", ")
        )?;
    }
    for pm in &sig.pdufa_mentions {
        writeln!(out, "Signals — PDUFA/Reg : {pm}")?;
    }
    for cm in &sig.cash_guidance_mentions {
        writeln!(out, "Signals — Cash      : {cm}")?;
    }
    for ev in &sig.financing_events {
        let net_tag = if ev.is_net_proceeds { "net" } else { "gross" };
        let debt_tag = if ev.adds_debt { " (+debt)" } else { "" };
        writeln!(
            out,
            "Signals — Financing : {} {} ({net_tag}){debt_tag}",
            ev.label,
            format_compact(ev.amount)
        )?;
    }
    if let Some(sh) = &sig.share_structure
        && let Some(pfw) = sh.pre_funded_warrant_shares
    {
        let common_s = sh
            .reported_common_shares
            .map(|c| format!(" vs {} common", format_compact(c)))
            .unwrap_or_default();
        writeln!(
            out,
            "Signals — Warrants  : {} pre-funded warrants{common_s}",
            format_compact(pfw)
        )?;
    }
    for dm in &sig.deal_economics_mentions {
        writeln!(out, "Signals — Deals     : {dm}")?;
    }
    Ok(())
}

fn find_tracked_trial_by_nct(store: &Store, raw_nct: &str) -> Result<ClinicalTrial, CliError> {
    let normalized = normalize_nct_id(raw_nct).map_err(CliError::InvalidInput)?;
    let grouped = store.list_all_clinical_trials_grouped()?;
    for trials in grouped.into_values() {
        if let Some(found) = trials
            .into_iter()
            .find(|t| t.nct_id.eq_ignore_ascii_case(&normalized))
        {
            return Ok(found);
        }
    }
    Err(CliError::InvalidInput(format!(
        "tracked clinical trial '{normalized}' not found"
    )))
}

fn write_runway_lines<W: Write>(out: &mut W, summary: &RunwaySummary) -> Result<(), CliError> {
    let ccy = &summary.reporting_currency;
    if let Some(cash) = summary.total_cash {
        let tag = if summary.cash_is_override {
            " (pro-forma override)"
        } else if summary.cash_is_pro_forma {
            " (auto pro-forma)"
        } else {
            ""
        };
        writeln!(out, "  Total Cash  : {} {ccy}{tag}", format_compact(cash))?;
        if summary.cash_is_pro_forma
            && let (Some(rep), Some(delta)) = (summary.reported_cash, summary.pro_forma_cash_delta)
        {
            writeln!(
                out,
                "    Breakdown : {} reported + {} post-quarter financing",
                format_compact(rep),
                format_compact(delta)
            )?;
        }
    }
    if let Some(debt) = summary.total_debt {
        let tag = if summary.debt_is_override {
            " (pro-forma override)"
        } else if summary.debt_is_pro_forma {
            " (auto pro-forma)"
        } else {
            ""
        };
        writeln!(out, "  Total Debt  : {} {ccy}{tag}", format_compact(debt))?;
    }
    for ev in &summary.post_quarter_financings {
        let d = ev
            .filing_date
            .map(|dt| format!("{dt} · "))
            .unwrap_or_default();
        let kind = if ev.adds_debt { " +debt" } else { "" };
        writeln!(
            out,
            "  Post-Qtr    : {d}{} ({}{kind})",
            ev.label,
            format_compact(ev.amount)
        )?;
    }
    if let Some(pfw) = summary.pre_funded_warrant_shares {
        let fd = summary
            .fully_diluted_shares
            .map(|v| format!(" → {} FD shares", format_compact(v)))
            .unwrap_or_default();
        writeln!(
            out,
            "  PF Warrants : {} pre-funded warrants{fd}",
            format_compact(pfw)
        )?;
    }
    match summary.status {
        RunwayStatus::CashFlowPositive => {
            writeln!(out, "  Runway      : Cash-Flow Positive")?;
        }
        RunwayStatus::Burning => {
            if let Some(burn) = summary.effective_quarterly_burn {
                let tag = if summary.burn_is_override {
                    " (pro-forma)"
                } else {
                    ""
                };
                writeln!(out, "  Burn / Qtr  : {} {ccy}{tag}", format_compact(burn))?;
            }
            if let Some(months) = summary.runway_months {
                let out_str = summary
                    .cash_out_date
                    .map(|d| format!(" (est. cash-out {d})"))
                    .unwrap_or_default();
                writeln!(
                    out,
                    "  Runway      : {months} months [{:?}]{out_str}",
                    summary.tier
                )?;
            }
        }
        RunwayStatus::Unknown => {
            writeln!(out, "  Runway      : Unknown (missing cash or burn)")?;
        }
    }
    if let Some(d1) = summary.dilution_1y_pct {
        writeln!(out, "  Dilution 1Y : {d1:+}%")?;
    }
    if let Some(d3) = summary.dilution_3y_pct {
        writeln!(out, "  Dilution 3Y : {d3:+}%")?;
    }
    Ok(())
}

pub(super) fn format_compact(v: Decimal) -> String {
    let abs = v.abs();
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if abs >= dec!(1_000_000_000) {
        format!("{sign}{:.2}B", (abs / dec!(1_000_000_000)).round_dp(2))
    } else if abs >= dec!(1_000_000) {
        format!("{sign}{:.1}M", (abs / dec!(1_000_000)).round_dp(1))
    } else if abs >= dec!(1_000) {
        format!("{sign}{:.1}K", (abs / dec!(1_000)).round_dp(1))
    } else {
        format!("{v}")
    }
}

pub(super) fn resolve_sec_user_agent_cli(store: &Store) -> Result<String, CliError> {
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
    Err(CliError::Research(ResearchDataError::NotConfigured(
        "SEC User-Agent is not configured. Set TOME_SEC_USER_AGENT or configure it in the web UI Settings.".into(),
    )))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_catalysts<W: Write>(
    store: &Store,
    held_only: bool,
    days: Option<i64>,
    include_all: bool,
    limit: Option<usize>,
    summary: bool,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    if let Some(d) = days
        && d < 0
    {
        return Err(CliError::InvalidInput(
            "--days must be a non-negative integer".into(),
        ));
    }

    let today = Utc::now().date_naive();
    let held_ids = store.list_held_asset_ids()?;
    let watchlisted_ids = store.list_all_watchlisted_asset_ids()?;
    let assets: HashMap<AssetId, crate::domain::asset::Asset> = store
        .list_assets()?
        .into_iter()
        .map(|a| (a.id(), a))
        .collect();

    let (from_date, to_date) = match (days, include_all) {
        (Some(d), _) => {
            let end = Duration::try_days(d)
                .and_then(|delta| today.checked_add_signed(delta))
                .ok_or_else(|| CliError::InvalidInput("--days value is out of range".into()))?;
            (Some(today), Some(end))
        }
        (None, false) => {
            let end = Duration::try_days(90)
                .and_then(|delta| today.checked_add_signed(delta))
                .ok_or_else(|| CliError::InvalidInput("--days value is out of range".into()))?;
            (None, Some(end))
        }
        (None, true) => (None, None),
    };

    let filter = CatalystFilter {
        outcome: if include_all {
            None
        } else {
            Some(CatalystOutcome::Upcoming)
        },
        from_date,
        to_date,
        ..Default::default()
    };

    let catalysts = store.list_catalysts(&filter)?;
    let mut rows = Vec::new();
    for c in catalysts {
        let is_held = held_ids.contains(&c.asset_id);
        let is_watched = watchlisted_ids.contains(&c.asset_id);
        if held_only && !is_held {
            continue;
        }
        let Some(asset) = assets.get(&c.asset_id) else {
            continue;
        };
        let scope = if is_held {
            "HELD"
        } else if is_watched {
            "WATCH"
        } else {
            "OTHER"
        };
        let days_until = (c.target_date - today).num_days();
        rows.push(CatalystJsonRow {
            ticker: asset.ticker().as_str().to_string(),
            asset_name: asset.name().to_string(),
            scope,
            days_until,
            catalyst: c,
        });
    }

    if let Some(lim) = limit
        && lim > 0
        && rows.len() > lim
    {
        rows.truncate(lim);
    }

    if as_json {
        if summary {
            let slim: Vec<_> = rows
                .iter()
                .map(|r| {
                    json!({
                        "date_label": r.catalyst.date_label,
                        "target_date": r.catalyst.target_date,
                        "days_until": r.days_until,
                        "ticker": r.ticker,
                        "scope": r.scope,
                        "type": r.catalyst.catalyst_type.as_str(),
                        "impact": r.catalyst.impact.as_str(),
                        "outcome": r.catalyst.outcome.as_str(),
                        "title": r.catalyst.title,
                    })
                })
                .collect();
            output.write_json(out, &slim)?;
        } else {
            output.write_json(out, &rows)?;
        }
        return Ok(());
    }

    if rows.is_empty() {
        writeln!(out, "No matching catalysts found.")?;
        return Ok(());
    }

    if output.compact {
        let tsv_rows: Vec<Vec<String>> = rows
            .into_iter()
            .map(|r| {
                let countdown = if r.days_until == 0 {
                    "today".to_string()
                } else if r.days_until > 0 {
                    format!("+{}d", r.days_until)
                } else {
                    format!("{}d", r.days_until)
                };
                vec![
                    r.catalyst.date_label,
                    countdown,
                    r.ticker,
                    r.scope.to_string(),
                    r.catalyst.catalyst_type.as_str().to_string(),
                    r.catalyst.impact.as_str().to_string(),
                    r.catalyst.outcome.as_str().to_string(),
                    r.catalyst.title,
                ]
            })
            .collect();
        write!(
            out,
            "{}",
            render_tsv(
                &[
                    "DATE", "IN", "TICKER", "SCOPE", "TYPE", "IMPACT", "OUTCOME", "TITLE"
                ],
                &tsv_rows
            )
        )?;
        return Ok(());
    }

    writeln!(
        out,
        "{:<12} {:>7} {:<8} {:<6} {:<15} {:<7} {:<10} TITLE",
        "DATE/WINDOW", "IN", "TICKER", "SCOPE", "TYPE", "IMPACT", "OUTCOME"
    )?;
    writeln!(out, "{}", "-".repeat(92))?;
    for r in rows {
        let countdown = if r.days_until == 0 {
            "today".to_string()
        } else if r.days_until > 0 {
            format!("+{}d", r.days_until)
        } else {
            format!("{}d", r.days_until)
        };
        writeln!(
            out,
            "{:<12} {:>7} {:<8} {:<6} {:<15} {:<7} {:<10} {}",
            r.catalyst.date_label,
            countdown,
            r.ticker,
            r.scope,
            r.catalyst.catalyst_type.as_str(),
            r.catalyst.impact.as_str(),
            r.catalyst.outcome.as_str(),
            r.catalyst.title,
        )?;
    }
    Ok(())
}
