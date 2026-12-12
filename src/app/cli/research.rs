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
    ResearchServices, build_asset_catalyst_risk, build_asset_forensics,
    build_offline_calibration_scorecard, build_offline_program_conviction_tree,
    build_offline_program_pk_pd, build_offline_targets_radar, build_offline_trial_safety_forensics,
    build_portfolio_moa_exposure,
};
use crate::app::storage::{CatalystFilter, Store};
use crate::domain::alerts::NewResearchAlert;
use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::research::{
    AssetExternalId, BiotechFinancials, Catalyst, CatalystOutcome, ClinicalTrial, PROVIDER_SEC_CIK,
    RunwayStatus, RunwaySummary, TrialDiff, normalize_nct_id, normalize_sec_cik,
};
use crate::engine::alerts::{
    evaluate_low_runway_alert, evaluate_press_release_alerts, evaluate_sec_filing_alerts,
    evaluate_trial_shift_alert, policy_map,
};
use crate::engine::dossier::render_dossier_markdown;
use crate::engine::protocol_forensics::cross_examine_protocols;
use crate::engine::research::compute_runway;
use crate::engine::trial_analysis::apply_trial_hit;
use crate::ids::AssetId;
use crate::research_data::ResearchDataError;

use super::{CliError, ResearchCommand, require_existing_asset, resolve_portfolio};

const KEY_SEC_USER_AGENT: &str = "sec_user_agent";
const ENV_SEC_USER_AGENT: &str = "TOME_SEC_USER_AGENT";

#[derive(Serialize)]
struct SyncJsonOutput {
    ticker: String,
    cik: Option<String>,
    entity_name: Option<String>,
    filings_total: Option<usize>,
    filings_new: Option<usize>,
    runway: Option<RunwaySummary>,
    trials_synced: Option<usize>,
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

pub(super) async fn handle_research<W: Write>(
    action: ResearchCommand,
    store: &Store,
    services: &ResearchServices,
    out: &mut W,
) -> Result<(), CliError> {
    match action {
        ResearchCommand::Sync {
            ticker,
            exchange,
            cik,
            filings_only,
            runway_only,
            trials_only,
            prs_only,
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let sync_filings = !runway_only && !trials_only && !prs_only;
            let sync_runway = !filings_only && !trials_only && !prs_only;
            let sync_trials = !filings_only && !runway_only && !prs_only;
            let sync_prs = !filings_only && !runway_only && !trials_only;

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
            let mut filings_total: Option<usize> = None;
            let mut filings_new: Option<usize> = None;
            let mut runway_summary: Option<RunwaySummary> = None;
            let mut trials_synced: Option<usize> = None;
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
                    external_id: res.cik,
                    metadata_json: meta,
                    synced_at: now,
                })?;
                let new_count = store.upsert_sec_filings_batch(&res.filings)?;
                let cached = store.list_sec_filings(asset.id(), None, None)?;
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
                let summary = compute_runway(&fin, now.date_naive());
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
                if !existing.is_empty() || trials_only {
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
                    filings_total,
                    filings_new,
                    runway: runway_summary,
                    trials_synced,
                    trials_changed,
                    trial_diffs,
                    trial_errors,
                    prs_fetched,
                    prs_new,
                    pr_error,
                    alerts_created,
                };
                writeln!(out, "{}", serde_json::to_string_pretty(&payload)?)?;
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
            if let (Some(total), Some(new_c)) = (filings_total, filings_new) {
                writeln!(out, "  SEC Filings : {total} cached ({new_c} new)")?;
            }
            if let Some(summary) = &runway_summary {
                write_runway_lines(out, summary)?;
            }
            if let (Some(synced), Some(changed)) = (trials_synced, trials_changed) {
                writeln!(out, "  NCT Trials  : {synced} synced ({changed} changed)")?;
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
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let cik = store
                .get_asset_external_id(asset.id(), PROVIDER_SEC_CIK)?
                .map(|e| e.external_id);
            let financials = store.get_biotech_financials(asset.id())?;
            let summary = financials
                .as_ref()
                .map(|f| compute_runway(f, Utc::now().date_naive()));

            if as_json {
                let payload = RunwayJsonOutput {
                    ticker: asset.ticker().as_str().to_string(),
                    cik,
                    financials,
                    summary,
                };
                writeln!(out, "{}", serde_json::to_string_pretty(&payload)?)?;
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
            output,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let dossier =
                build_asset_dossier(store, asset.id())?.ok_or(CliError::AssetNotFound(ticker))?;

            let rendered = if as_json {
                serde_json::to_string_pretty(&dossier)?
            } else {
                render_dossier_markdown(&dossier)
            };

            if let Some(path) = output {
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
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let today = Utc::now().date_naive();
            let report = build_asset_catalyst_risk(store, asset.id(), today)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if as_json {
                writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
                return Ok(());
            }
            let iv = &report.implied_valuation;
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
                writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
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
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let today = Utc::now().date_naive();
            let report = build_asset_forensics(store, asset.id(), today)
                .map_err(|e| CliError::InvalidInput(e.to_string()))?;
            if as_json {
                writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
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
                writeln!(out, "{}", serde_json::to_string_pretty(&radar)?)?;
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
                writeln!(out, "{}", serde_json::to_string_pretty(&result)?)?;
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
                writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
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
                writeln!(out, "{}", serde_json::to_string_pretty(&payload)?)?;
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
                writeln!(out, "{}", serde_json::to_string_pretty(&scorecard)?)?;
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
                writeln!(out, "{}", serde_json::to_string_pretty(&payload)?)?;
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
    }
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
            " (pro-forma)"
        } else {
            ""
        };
        writeln!(out, "  Total Cash  : {} {ccy}{tag}", format_compact(cash))?;
    }
    if let Some(debt) = summary.total_debt {
        let tag = if summary.debt_is_override {
            " (pro-forma)"
        } else {
            ""
        };
        writeln!(out, "  Total Debt  : {} {ccy}{tag}", format_compact(debt))?;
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

fn format_compact(v: Decimal) -> String {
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

fn resolve_sec_user_agent_cli(store: &Store) -> Result<String, CliError> {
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

pub(super) fn handle_catalysts<W: Write>(
    store: &Store,
    held_only: bool,
    days: Option<i64>,
    include_all: bool,
    as_json: bool,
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

    if as_json {
        writeln!(out, "{}", serde_json::to_string_pretty(&rows)?)?;
        return Ok(());
    }

    if rows.is_empty() {
        writeln!(out, "No matching catalysts found.")?;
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
