//! CLI handlers for `tome research ...` (Phase 6B: SEC EDGAR filings & XBRL runway).

use std::io::Write;

use chrono::Utc;
use rust_decimal::Decimal;
use rust_decimal::dec;
use serde::Serialize;
use serde_json::json;

use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::research::{
    AssetExternalId, BiotechFinancials, PROVIDER_SEC_CIK, RunwayStatus, RunwaySummary,
    normalize_sec_cik,
};
use crate::engine::research::compute_runway;
use crate::research_data::ResearchDataError;

use super::{CliError, ResearchCommand, require_existing_asset};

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
            json: as_json,
        } => {
            let asset = require_existing_asset(store, &ticker, exchange.as_deref())?;
            let user_agent = resolve_sec_user_agent_cli(store)?;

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

            let now = Utc::now();

            if !runway_only {
                let res = services
                    .filings
                    .fetch_filings(&asset, active_cik.as_deref(), &user_agent)
                    .await?;
                let cik_changed = stored_cik.as_deref().is_some_and(|prev| prev != res.cik);
                if cik_changed {
                    store.delete_sec_filings_for_asset(asset.id())?;
                }
                active_cik = Some(res.cik.clone());
                stored_cik = Some(res.cik.clone());
                if res.entity_name.is_some() {
                    entity_name = res.entity_name.clone();
                }
                let mut meta_map = serde_json::Map::new();
                if let Some(name) = entity_name.as_deref() {
                    meta_map.insert("entity_name".into(), json!(name));
                }
                meta_map.insert("filings_synced_at".into(), json!(now.to_rfc3339()));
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
                let total = store.list_sec_filings(asset.id(), None, None)?.len();
                filings_total = Some(total);
                filings_new = Some(new_count);
            }

            if !filings_only {
                let snap = services
                    .xbrl
                    .fetch_xbrl_financials(&asset, active_cik.as_deref(), &user_agent)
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
                runway_summary = Some(compute_runway(&fin, now.date_naive()));
            }

            if as_json {
                let payload = SyncJsonOutput {
                    ticker: asset.ticker().as_str().to_string(),
                    cik: active_cik,
                    entity_name,
                    filings_total,
                    filings_new,
                    runway: runway_summary,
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
    }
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
