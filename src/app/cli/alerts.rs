//! CLI handlers for `tome alerts check` and `tome alerts digest` (Phase 6E).

use std::collections::HashMap;
use std::io::Write;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;

use crate::app::notifier::Notifier;
use crate::app::poller::{AlertCheckReport, ResolvedAlertSettings, WeeklyDigestReport};
use crate::app::server::ResearchServices;
use crate::app::storage::{CatalystFilter, Store};
use crate::domain::alerts::{AlertDeliveryMode, AlertScope, NewResearchAlert, PressRelease};
use crate::domain::asset::Asset;
use crate::domain::research::{PROVIDER_SEC_CIK, RunwaySummary};
use crate::engine::alerts::{
    DigestAssetInput, build_weekly_digest, evaluate_catalyst_alerts, evaluate_low_runway_alert,
    evaluate_press_release_alerts, evaluate_price_spike_alert, evaluate_sec_filing_alerts,
    policy_map, render_digest_markdown,
};
use crate::engine::research::compute_runway;
use crate::ids::AssetId;
use crate::market_data::MarketDataProvider;

use super::{AlertsCommand, CliError};

pub(super) async fn handle_alerts<P: MarketDataProvider, W: Write>(
    action: AlertsCommand,
    store: &Store,
    provider: &P,
    services: &ResearchServices,
    out: &mut W,
) -> Result<(), CliError> {
    let notifier = Notifier::new();
    match action {
        AlertsCommand::Check {
            notify,
            sync,
            json: as_json,
        } => {
            let scoped_assets = load_scoped_assets_cli(store)?;
            let db_settings = store.list_settings()?;
            let settings = ResolvedAlertSettings::from_db(&db_settings);
            let policies = policy_map(&store.list_alert_policies()?);

            let mut prs_synced = 0usize;
            let mut fresh_prs_by_asset: HashMap<AssetId, Vec<PressRelease>> = HashMap::new();
            let mut quotes_by_asset: HashMap<AssetId, (Decimal, Decimal, DateTime<Utc>)> =
                HashMap::new();

            if sync {
                for (asset, _) in &scoped_assets {
                    let ir_url = store.get_asset_feed(asset.id())?.and_then(|f| f.ir_rss_url);
                    if let Ok(fetched) = services
                        .press_releases
                        .fetch_press_releases(asset, ir_url.as_deref(), &settings.pr_keywords)
                        .await
                    {
                        let (was_first, newly) = store.save_press_releases(asset.id(), &fetched)?;
                        prs_synced += 1;
                        if !was_first && !newly.is_empty() {
                            fresh_prs_by_asset.insert(asset.id(), newly);
                        }
                    }

                    if let Ok(qs) = provider.quote_summary(asset).await {
                        if let Some(pct) = qs.day_change_pct {
                            quotes_by_asset.insert(asset.id(), (qs.price, pct, qs.as_of));
                        }
                        let _ = store.upsert_cached_quote(asset.market_symbol(), &qs);
                    }
                }
            }

            let now = Utc::now();
            let today = now.date_naive();
            let eval_cfg = settings.eval_config();
            let mut candidates: Vec<NewResearchAlert> = Vec::new();

            for (asset, scope) in &scoped_assets {
                let catalysts = store.list_asset_catalysts(asset.id())?;
                candidates.extend(evaluate_catalyst_alerts(
                    asset, *scope, &catalysts, &policies, &eval_cfg, now,
                ));

                if let Some(newly) = fresh_prs_by_asset.get(&asset.id()) {
                    candidates.extend(evaluate_press_release_alerts(
                        asset, *scope, newly, &policies, &eval_cfg, now,
                    ));
                }

                let baseline_accessions: std::collections::HashSet<String> = store
                    .get_asset_external_id(asset.id(), PROVIDER_SEC_CIK)?
                    .and_then(|ext| ext.metadata_json)
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                    .and_then(|v| {
                        v.get("baseline_accessions")
                            .and_then(|a| a.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|item| item.as_str().map(str::to_string))
                                    .collect()
                            })
                    })
                    .unwrap_or_default();
                let filings: Vec<_> = store
                    .list_sec_filings(asset.id(), None, Some(20))?
                    .into_iter()
                    .filter(|f| !baseline_accessions.contains(&f.accession_number))
                    .collect();
                candidates.extend(evaluate_sec_filing_alerts(
                    asset, *scope, &filings, &policies, &eval_cfg, now,
                ));

                if let Some(fin) = store.get_biotech_financials(asset.id())? {
                    let runway = compute_runway(&fin, today);
                    if let Some(alert) =
                        evaluate_low_runway_alert(asset, *scope, &runway, &policies, &eval_cfg, now)
                    {
                        candidates.push(alert);
                    }
                }

                let quote_triple = quotes_by_asset.get(&asset.id()).copied().or_else(|| {
                    store
                        .get_cached_quote(asset.market_symbol())
                        .ok()
                        .flatten()
                        .and_then(|q| q.day_change_pct.map(|pct| (q.price, pct, q.as_of)))
                });
                if let Some((price, day_pct, quote_as_of)) = quote_triple
                    && let Some(alert) = evaluate_price_spike_alert(
                        asset,
                        *scope,
                        price,
                        day_pct,
                        quote_as_of,
                        &policies,
                        &eval_cfg,
                        now,
                    )
                {
                    candidates.push(alert);
                }
            }

            let inserted = store.insert_alerts_deduped(&candidates)?;
            let mut pushed_count = 0usize;
            let mut push_errors = Vec::new();

            if notify && !inserted.is_empty() {
                let channels: Vec<_> = store
                    .list_notification_channels()?
                    .into_iter()
                    .filter(|c| c.enabled)
                    .collect();
                let mut notified_ids = Vec::new();
                for alert in &inserted {
                    if alert.delivery_mode != AlertDeliveryMode::InstantPush {
                        continue;
                    }
                    let mut any_ok = false;
                    for ch in &channels {
                        match notifier.send_alert(ch, alert).await {
                            Ok(()) => {
                                any_ok = true;
                                pushed_count += 1;
                                let _ =
                                    store.record_channel_delivery(ch.id, Some(Utc::now()), None);
                            }
                            Err(e) => {
                                push_errors.push(format!("{}: {e}", ch.name));
                                let _ = store.record_channel_delivery(ch.id, None, Some(&e));
                            }
                        }
                    }
                    if any_ok {
                        notified_ids.push(alert.id);
                    }
                }
                if !notified_ids.is_empty() {
                    store.mark_alerts_notified(&notified_ids)?;
                }
            }

            let report = AlertCheckReport {
                checked_assets: scoped_assets.len(),
                prs_synced,
                new_alerts: inserted.len(),
                pushed_count,
                push_errors,
                alerts: inserted,
            };

            if as_json {
                writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
            } else {
                writeln!(
                    out,
                    "Checked {} asset(s) ({} PR feeds synced): {} new alert(s), {} push(es) sent.",
                    report.checked_assets,
                    report.prs_synced,
                    report.new_alerts,
                    report.pushed_count
                )?;
                for a in &report.alerts {
                    writeln!(out, "  [{}] {} — {}", a.delivery_mode, a.severity, a.title)?;
                }
                for err in &report.push_errors {
                    writeln!(out, "  ! push error: {err}")?;
                }
            }
            if notify && !report.push_errors.is_empty() {
                return Err(CliError::NotificationFailed(report.push_errors.join("; ")));
            }
            Ok(())
        }
        AlertsCommand::Digest {
            days,
            notify,
            json: as_json,
        } => {
            if let Some(d) = days
                && !(1..=90).contains(&d)
            {
                return Err(CliError::InvalidInput(
                    "--days must be between 1 and 90".into(),
                ));
            }
            let now = Utc::now();
            let today = now.date_naive();
            let db_settings = store.list_settings()?;
            let settings = ResolvedAlertSettings::from_db(&db_settings);
            let horizon_days = days
                .unwrap_or(settings.weekly_digest_horizon_days)
                .clamp(1, 90);

            let scoped = load_scoped_assets_cli(store)?;
            let all_cats = store.list_catalysts(&CatalystFilter::default())?;
            let mut cats_by_asset: HashMap<AssetId, Vec<_>> = HashMap::new();
            for c in all_cats {
                cats_by_asset.entry(c.asset_id).or_default().push(c);
            }
            let mut runways_by_asset: HashMap<AssetId, RunwaySummary> = HashMap::new();
            for fin in store.list_biotech_financials()? {
                runways_by_asset.insert(fin.asset_id, compute_runway(&fin, today));
            }
            let mut ticker_map: HashMap<AssetId, String> = HashMap::new();
            for (a, _) in &scoped {
                ticker_map.insert(a.id(), a.ticker().as_str().to_string());
            }

            let empty_cats = Vec::new();
            let inputs: Vec<DigestAssetInput<'_>> = scoped
                .iter()
                .map(|(asset, scope)| DigestAssetInput {
                    asset,
                    scope: *scope,
                    catalysts: cats_by_asset.get(&asset.id()).unwrap_or(&empty_cats),
                    runway: runways_by_asset.get(&asset.id()),
                })
                .collect();

            let pending_alerts = store.list_pending_digest_alerts()?;
            let policies = policy_map(&store.list_alert_policies()?);
            let digest = build_weekly_digest(
                &inputs,
                &pending_alerts,
                &ticker_map,
                &policies,
                settings.runway_warning_months,
                horizon_days,
                now,
            );
            let markdown = render_digest_markdown(&digest);

            let mut dispatched_channels = 0usize;
            let mut push_errors = Vec::new();
            if notify {
                let channels: Vec<_> = store
                    .list_notification_channels()?
                    .into_iter()
                    .filter(|c| c.enabled)
                    .collect();
                for ch in &channels {
                    match notifier.send_digest(ch, &digest).await {
                        Ok(()) => {
                            dispatched_channels += 1;
                            let _ = store.record_channel_delivery(ch.id, Some(Utc::now()), None);
                        }
                        Err(e) => {
                            push_errors.push(format!("{}: {e}", ch.name));
                            let _ = store.record_channel_delivery(ch.id, None, Some(&e));
                        }
                    }
                }
                if dispatched_channels > 0 {
                    let included = digest.included_alert_ids();
                    store.mark_alerts_notified(&included)?;
                }
            }

            let report = WeeklyDigestReport {
                digest,
                markdown,
                dispatched_channels,
                push_errors,
            };

            if as_json {
                writeln!(out, "{}", serde_json::to_string_pretty(&report)?)?;
            } else {
                write!(out, "{}", report.markdown)?;
                if notify {
                    writeln!(
                        out,
                        "Dispatched digest to {} channel(s).",
                        report.dispatched_channels
                    )?;
                    for err in &report.push_errors {
                        writeln!(out, "  ! push error: {err}")?;
                    }
                }
            }
            if notify && !report.push_errors.is_empty() {
                return Err(CliError::NotificationFailed(report.push_errors.join("; ")));
            }
            Ok(())
        }
    }
}

fn load_scoped_assets_cli(store: &Store) -> Result<Vec<(Asset, AlertScope)>, CliError> {
    let held = store.list_held_asset_ids()?;
    let watch = store.list_all_watchlisted_asset_ids()?;
    let mut out = Vec::new();
    for asset in store.list_assets()? {
        if held.contains(&asset.id()) {
            out.push((asset, AlertScope::Held));
        } else if watch.contains(&asset.id()) {
            out.push((asset, AlertScope::Watchlist));
        }
    }
    Ok(out)
}
