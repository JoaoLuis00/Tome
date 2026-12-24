//! Single-call `tome research brief <TICKER>` handler combining market snapshot,
//! cash runway, 7-rule scorecard, top catalysts, 13F specialist ownership,
//! operational forensics, unread alerts, and latest cached filing signals.

use std::io::Write;

use chrono::{NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::Serialize;

use crate::app::server::{
    ResearchServices, build_asset_forensics, build_asset_scorecard,
    compute_asset_runway_from_store, load_cached_usd_fx_rates, load_latest_fund_quarters,
};
use crate::app::storage::{AlertFilter, Store};
use crate::domain::alerts::{AlertSeverity, ResearchAlert};
use crate::domain::funds::FundCategory;
use crate::domain::operational_forensics::DistressLevel;
use crate::domain::research::{
    CatalystOutcome, FinancingEventSignal, IpoStatus, RunwayStatus, RunwayTier,
};
use crate::engine::filing_extract::extract_filing_signals;
use crate::engine::funds::{FundLatestQuarter, compute_ticker_fund_ownership};
use crate::engine::research::{compute_enterprise_value_usd, resolve_pro_forma_market_cap};
use crate::engine::trial_analysis::is_active_phase1_to_3_trial;
use crate::market_data::MarketDataProvider;

use super::format::format_money;
use super::output::{OutputOptions, sanitize_tsv_cell};
use super::quick_screen::{
    QuickScreenCliSyncSummary, resolve_or_register_for_quick_screen, run_resilient_full_sync,
    truncate_text,
};
use super::research::format_compact;
use super::{CliError, require_existing_asset};

#[derive(Serialize)]
struct BriefMarketSnapshot {
    currency: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    price: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    day_change_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    fifty_two_week_low: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    fifty_two_week_high: Option<Decimal>,
    market_cap: Option<u64>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pro_forma_market_cap: Option<Decimal>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    market_cap_is_pro_forma: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    est_ev_usd: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    analyst_target_mean: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    analyst_upside_pct: Option<Decimal>,
}

#[derive(Serialize)]
struct BriefRunwaySnapshot {
    #[serde(default, with = "rust_decimal::serde::str_option")]
    total_cash: Option<Decimal>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    cash_is_pro_forma: bool,
    cash_currency: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    total_debt: Option<Decimal>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    debt_is_pro_forma: bool,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    quarterly_burn: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    runway_months: Option<Decimal>,
    tier: Option<RunwayTier>,
    status: Option<RunwayStatus>,
    cash_out_date: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shelf_atm_notes: Option<String>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pre_funded_warrant_shares: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[serde(skip_serializing_if = "Option::is_none")]
    fully_diluted_shares: Option<Decimal>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    post_quarter_financings: Vec<FinancingEventSignal>,
}

#[derive(Serialize)]
struct BriefScorecardRule {
    rule: u8,
    title: String,
    status: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    flags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence: Option<String>,
}

#[derive(Serialize)]
struct BriefScorecard {
    grade: String,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    score_pct: Option<Decimal>,
    pass_count: usize,
    watch_count: usize,
    fail_count: usize,
    needs_data_count: usize,
    verdict: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    rules: Vec<BriefScorecardRule>,
}

#[derive(Serialize)]
struct BriefCatalyst {
    date: NaiveDate,
    date_label: String,
    days_until: i64,
    kind: String,
    impact: String,
    title: String,
    source: &'static str,
}

#[derive(Serialize)]
struct BriefFundHolder {
    fund: String,
    #[serde(with = "rust_decimal::serde::str")]
    value_usd: Decimal,
    change: String,
}

#[derive(Serialize)]
struct BriefFundsSummary {
    specialist_count: usize,
    total_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    top_specialists: Vec<BriefFundHolder>,
}

#[derive(Serialize)]
struct BriefForensicsSummary {
    distress_level: Option<DistressLevel>,
    cluster_count: usize,
    material_8k_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    clusters: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent_8k_items: Vec<String>,
}

#[derive(Serialize)]
struct BriefAlertItem {
    severity: AlertSeverity,
    kind: String,
    unread: bool,
    triggered_at: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
}

#[derive(Serialize)]
struct BriefAlertsSummary {
    unread_count: usize,
    total_recent: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent: Vec<BriefAlertItem>,
}

#[derive(Serialize)]
struct BriefLatestFiling {
    filing_date: Option<NaiveDate>,
    form_type: String,
    doc_role: String,
    accession_number: String,
    excerpt: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    nct_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    p_values: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hazard_ratios: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    endpoint_met: Option<bool>,
}

#[derive(Serialize)]
struct BriefPressRelease {
    date: NaiveDate,
    source: String,
    is_material_pr: bool,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Serialize)]
struct ResearchBriefPayload {
    ticker: String,
    asset_name: String,
    exchange: String,
    as_of: NaiveDate,
    held: bool,
    in_watchlist: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    ipo_status: Option<IpoStatus>,
    market: BriefMarketSnapshot,
    runway: BriefRunwaySnapshot,
    scorecard: BriefScorecard,
    top_catalysts: Vec<BriefCatalyst>,
    specialist_13f: BriefFundsSummary,
    forensics: BriefForensicsSummary,
    alerts: BriefAlertsSummary,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent_press_releases: Vec<BriefPressRelease>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latest_filing: Option<BriefLatestFiling>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sync_summary: Option<QuickScreenCliSyncSummary>,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_research_brief<P: MarketDataProvider, W: Write>(
    store: &Store,
    provider: &P,
    services: &ResearchServices,
    ticker: &str,
    exchange: Option<&str>,
    sync: bool,
    limit: usize,
    summary: bool,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let item_limit = limit.clamp(1, 50);
    let mut warnings = Vec::new();

    let (asset, sync_summary) = if sync {
        let (asset, registered_new) = resolve_or_register_for_quick_screen(
            store,
            provider,
            ticker,
            exchange,
            false,
            &mut warnings,
        )
        .await?;
        if registered_new {
            let _ = store.relink_fund_holding_assets()?;
        }
        let s = run_resilient_full_sync(store, provider, services, &asset, &mut warnings).await?;
        (asset, Some(s))
    } else {
        (require_existing_asset(store, ticker, exchange)?, None)
    };

    let today = Utc::now().date_naive();
    let held = store.list_held_asset_ids()?.contains(&asset.id());
    let in_watchlist = store
        .list_all_watchlisted_asset_ids()?
        .contains(&asset.id());

    // 1. Market & EV
    let fx = load_cached_usd_fx_rates(store)?;
    let quote = store.get_cached_quote(asset.market_symbol())?;
    let fundamentals = store.get_cached_fundamentals(asset.market_symbol())?;
    let financials = store.get_biotech_financials(asset.id())?;
    let runway_eval = compute_asset_runway_from_store(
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
    let price = quote.as_ref().map(|q| q.price);
    let (effective_mcap, market_cap_is_pro_forma) =
        resolve_pro_forma_market_cap(reported_mcap, price, runway_eval.as_ref());

    let est_ev_usd = compute_enterprise_value_usd(
        effective_mcap,
        asset.currency(),
        runway_eval.as_ref().and_then(|r| r.total_cash),
        runway_eval.as_ref().and_then(|r| r.total_debt),
        runway_eval
            .as_ref()
            .map(|r| r.reporting_currency.as_str())
            .or_else(|| financials.as_ref().map(|f| f.reporting_currency.as_str())),
        &fx,
    );
    let analyst_target_mean = fundamentals.as_ref().and_then(|f| f.target_mean);
    let analyst_upside_pct = match (price, analyst_target_mean) {
        (Some(p), Some(pt)) if p > Decimal::ZERO => {
            Some((((pt - p) / p) * Decimal::ONE_HUNDRED).round_dp(1))
        }
        _ => None,
    };

    let market = BriefMarketSnapshot {
        currency: asset.currency().to_string(),
        price,
        day_change_pct: quote.as_ref().and_then(|q| q.day_change_pct),
        fifty_two_week_low: quote.as_ref().and_then(|q| q.fifty_two_week_low),
        fifty_two_week_high: quote.as_ref().and_then(|q| q.fifty_two_week_high),
        market_cap: fundamentals.as_ref().and_then(|f| f.market_cap),
        pro_forma_market_cap: market_cap_is_pro_forma.then_some(effective_mcap).flatten(),
        market_cap_is_pro_forma,
        est_ev_usd,
        analyst_target_mean,
        analyst_upside_pct,
    };

    // 2. Cash Runway
    let runway = BriefRunwaySnapshot {
        total_cash: runway_eval.as_ref().and_then(|r| r.total_cash),
        cash_is_pro_forma: runway_eval.as_ref().is_some_and(|r| r.cash_is_pro_forma),
        cash_currency: runway_eval
            .as_ref()
            .map(|r| r.reporting_currency.clone())
            .or_else(|| financials.as_ref().map(|f| f.reporting_currency.clone())),
        total_debt: runway_eval.as_ref().and_then(|r| r.total_debt),
        debt_is_pro_forma: runway_eval.as_ref().is_some_and(|r| r.debt_is_pro_forma),
        quarterly_burn: runway_eval
            .as_ref()
            .and_then(|r| r.effective_quarterly_burn),
        runway_months: runway_eval.as_ref().and_then(|r| r.runway_months),
        tier: runway_eval.as_ref().map(|r| r.tier),
        status: runway_eval.as_ref().map(|r| r.status),
        cash_out_date: runway_eval.as_ref().and_then(|r| r.cash_out_date),
        shelf_atm_notes: financials.as_ref().and_then(|f| f.shelf_atm_notes.clone()),
        pre_funded_warrant_shares: runway_eval
            .as_ref()
            .and_then(|r| r.pre_funded_warrant_shares),
        fully_diluted_shares: runway_eval.as_ref().and_then(|r| r.fully_diluted_shares),
        post_quarter_financings: runway_eval
            .as_ref()
            .map(|r| r.post_quarter_financings.clone())
            .unwrap_or_default(),
    };

    // 3. 7-Rule Scorecard
    let sc = build_asset_scorecard(store, asset.id(), today, None)
        .map_err(|e| CliError::InvalidInput(e.to_string()))?;
    let scorecard = BriefScorecard {
        grade: sc.overall_grade,
        score_pct: sc.overall_score_pct,
        pass_count: sc.pass_count,
        watch_count: sc.watch_count,
        fail_count: sc.fail_count,
        needs_data_count: sc.needs_data_count,
        verdict: sc.summary_verdict,
        rules: if summary {
            Vec::new()
        } else {
            sc.rules
                .into_iter()
                .map(|r| BriefScorecardRule {
                    rule: r.rule_number,
                    title: r.title,
                    status: r.effective_status.label().to_string(),
                    flags: r.flags,
                    evidence: if output.compact {
                        None
                    } else {
                        Some(truncate_text(&r.evidence, 120))
                    },
                })
                .collect()
        },
    };

    // 4. Top Catalysts (with active Phase 1–3 trial PCD fallback)
    let mut top_catalysts: Vec<BriefCatalyst> = store
        .list_asset_catalysts(asset.id())?
        .into_iter()
        .filter(|c| c.outcome == CatalystOutcome::Upcoming && c.target_date >= today)
        .map(|c| BriefCatalyst {
            days_until: (c.target_date - today).num_days(),
            date: c.target_date,
            date_label: c.date_label,
            kind: c.catalyst_type.as_str().to_string(),
            impact: c.impact.as_str().to_string(),
            title: c.title,
            source: "catalyst",
        })
        .collect();
    top_catalysts.sort_by_key(|c| c.date);
    top_catalysts.truncate(item_limit);

    if top_catalysts.is_empty() {
        let mut trial_cats: Vec<BriefCatalyst> = store
            .list_clinical_trials(asset.id())?
            .into_iter()
            .filter_map(|t| {
                let pcd = t.primary_completion_date?;
                if pcd < today {
                    return None;
                }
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
                let phase_tag = if t.phase.is_empty() {
                    "trial_pcd".to_string()
                } else {
                    t.phase.clone()
                };
                Some(BriefCatalyst {
                    days_until: (pcd - today).num_days(),
                    date: pcd,
                    date_label: pcd.to_string(),
                    kind: phase_tag,
                    impact: "high".to_string(),
                    title: format!("{} {}", t.nct_id, truncate_text(&t.brief_title, 64)),
                    source: "trial_pcd",
                })
            })
            .collect();
        trial_cats.sort_by_key(|c| c.date);
        trial_cats.truncate(item_limit);
        top_catalysts = trial_cats;
    }

    // 5. 13F Specialist Ownership
    let (_tracked, quarters) =
        load_latest_fund_quarters(store).map_err(|e| CliError::InvalidInput(e.to_string()))?;
    let fund_refs: Vec<FundLatestQuarter<'_>> = quarters
        .iter()
        .map(|item| FundLatestQuarter {
            fund: &item.fund,
            summary: &item.summary,
        })
        .collect();
    let specialist_13f = if fund_refs.is_empty() {
        BriefFundsSummary {
            specialist_count: 0,
            total_count: 0,
            top_specialists: Vec::new(),
        }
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
                r.fund_category == FundCategory::BiotechSpecialist && r.value_usd > Decimal::ZERO
            })
            .collect();
        let top_specialists = spec_rows
            .iter()
            .take(item_limit)
            .map(|r| BriefFundHolder {
                fund: r.fund_short_name.clone(),
                value_usd: r.value_usd,
                change: r.action.as_str().to_string(),
            })
            .collect();
        BriefFundsSummary {
            specialist_count: spec_rows.len(),
            total_count: own.holders_count,
            top_specialists,
        }
    };

    // 6. Operational Forensics
    let foren = build_asset_forensics(store, asset.id(), today)
        .map_err(|e| CliError::InvalidInput(e.to_string()))?;
    let forensics = BriefForensicsSummary {
        distress_level: foren.distress_level,
        cluster_count: foren.clusters.len(),
        material_8k_count: foren.recent_material_8k_items.len(),
        clusters: foren
            .clusters
            .into_iter()
            .take(item_limit)
            .map(|c| c.title)
            .collect(),
        recent_8k_items: if summary {
            Vec::new()
        } else {
            foren
                .recent_material_8k_items
                .into_iter()
                .take(item_limit)
                .map(|m| format!("{} Item {} {}", m.filing_date, m.item_code, m.item_label))
                .collect()
        },
    };

    // 7. Alerts for this asset
    let recent_alerts: Vec<ResearchAlert> = store.list_research_alerts(&AlertFilter {
        unread_only: false,
        kind: None,
        scope: None,
        asset_id: Some(asset.id()),
        limit: Some(item_limit),
    })?;
    let unread_count = recent_alerts.iter().filter(|a| a.read_at.is_none()).count();
    let alerts = BriefAlertsSummary {
        unread_count,
        total_recent: recent_alerts.len(),
        recent: recent_alerts
            .into_iter()
            .map(|a| BriefAlertItem {
                severity: a.severity,
                kind: a.kind.as_str().to_string(),
                unread: a.read_at.is_none(),
                triggered_at: a.triggered_at.date_naive().to_string(),
                title: a.title,
                body: if summary || output.compact {
                    None
                } else {
                    Some(truncate_text(&a.body, 140))
                },
            })
            .collect(),
    };

    // 8. Recent Press Releases
    let recent_press_releases: Vec<BriefPressRelease> = store
        .list_press_releases(asset.id(), item_limit)?
        .into_iter()
        .map(|pr| BriefPressRelease {
            date: pr.published_at.date_naive(),
            source: pr.source,
            is_material_pr: pr.is_material_pr,
            title: truncate_text(&pr.title, 140),
            url: if summary || output.compact {
                None
            } else {
                pr.url
            },
        })
        .collect();

    // 9. Latest Cached Filing
    let latest_filing = store
        .list_sec_filing_documents_for_asset(asset.id(), Some(1))?
        .into_iter()
        .next()
        .map(|doc| {
            let metas = store
                .list_sec_filing_document_metas(asset.id())
                .unwrap_or_default();
            let meta = metas
                .into_iter()
                .find(|m| m.accession_number == doc.accession_number && m.doc_role == doc.doc_role);
            let sig = extract_filing_signals(&doc.plain_text);
            BriefLatestFiling {
                filing_date: meta.as_ref().and_then(|m| m.filing_date),
                form_type: meta
                    .and_then(|m| m.form_type)
                    .unwrap_or_else(|| doc.doc_type.clone()),
                doc_role: doc.doc_role,
                accession_number: doc.accession_number,
                excerpt: truncate_text(&doc.excerpt, 160),
                nct_ids: sig.nct_ids,
                p_values: sig.p_values,
                hazard_ratios: sig.hazard_ratios,
                endpoint_met: sig.endpoint_met,
            }
        });

    let payload = ResearchBriefPayload {
        ticker: asset.ticker().as_str().to_string(),
        asset_name: asset.name().to_string(),
        exchange: asset.exchange().to_string(),
        as_of: today,
        held,
        in_watchlist,
        ipo_status: sc.ipo_status,
        market,
        runway,
        scorecard,
        top_catalysts,
        specialist_13f,
        forensics,
        alerts,
        recent_press_releases,
        latest_filing,
        sync_summary,
    };

    if as_json {
        return output.write_json(out, &payload);
    }

    render_brief_text(&payload, summary, output.compact, out)
}

fn render_brief_text<W: Write>(
    b: &ResearchBriefPayload,
    summary: bool,
    compact: bool,
    out: &mut W,
) -> Result<(), CliError> {
    let scope = match (b.held, b.in_watchlist) {
        (true, true) => "HELD+WATCH",
        (true, false) => "HELD",
        (false, true) => "WATCH",
        (false, false) => "TRACKED",
    };
    let price_s = b
        .market
        .price
        .map(|p| format!("{} {}", format_money(p), b.market.currency))
        .unwrap_or_else(|| "—".to_string());
    let mcap_s = if let Some(pf) = b.market.pro_forma_market_cap {
        format!("{} (PF)", format_compact(pf))
    } else {
        b.market
            .market_cap
            .map(|m| format_compact(Decimal::from(m)))
            .unwrap_or_else(|| "—".to_string())
    };
    let ev_s = b
        .market
        .est_ev_usd
        .map(format_compact)
        .unwrap_or_else(|| "—".to_string());
    let pt_s = match (b.market.analyst_target_mean, b.market.analyst_upside_pct) {
        (Some(pt), Some(up)) => format!("{} ({:+.1}%)", format_money(pt), up),
        (Some(pt), None) => format_money(pt),
        _ => "—".to_string(),
    };
    let cash_s = b
        .runway
        .total_cash
        .map(|c| {
            if b.runway.cash_is_pro_forma {
                format!("{} (PF)", format_compact(c))
            } else {
                format_compact(c)
            }
        })
        .unwrap_or_else(|| "—".to_string());
    let runway_s = match b.runway.status {
        Some(RunwayStatus::CashFlowPositive) => "CF+".to_string(),
        Some(RunwayStatus::Burning) => match (b.runway.runway_months, b.runway.tier) {
            (Some(m), Some(tier)) => format!("{m}m [{tier:?}]"),
            (Some(m), None) => format!("{m}m"),
            _ => "—".to_string(),
        },
        _ => "—".to_string(),
    };
    let sc_s = match b.scorecard.score_pct {
        Some(pct) => format!(
            "{} ({pct}% {}P/{}W/{}F)",
            b.scorecard.grade,
            b.scorecard.pass_count,
            b.scorecard.watch_count,
            b.scorecard.fail_count
        ),
        None => format!(
            "{} ({}P/{}W/{}F)",
            b.scorecard.grade,
            b.scorecard.pass_count,
            b.scorecard.watch_count,
            b.scorecard.fail_count
        ),
    };
    let foren_s = match b.forensics.distress_level {
        Some(DistressLevel::High) => format!("HIGH ({} clusters)", b.forensics.cluster_count),
        Some(DistressLevel::Medium) => format!("MED ({} clusters)", b.forensics.cluster_count),
        None => "None".to_string(),
    };

    if compact {
        let ipo_col = b
            .ipo_status
            .as_ref()
            .map(|s| format!("\tipo={}", sanitize_tsv_cell(&s.label)))
            .unwrap_or_default();
        writeln!(
            out,
            "{}\t{}\t{}\tprice={}\tmcap={}\tev={}\tpt={}\tcash={}\trunway={}\tsc={}\t13f={}spec/{}tot\tforensics={}\tunread_alerts={}{ipo_col}",
            b.ticker,
            b.exchange,
            scope,
            price_s,
            mcap_s,
            ev_s,
            pt_s,
            cash_s,
            runway_s,
            sc_s,
            b.specialist_13f.specialist_count,
            b.specialist_13f.total_count,
            foren_s,
            b.alerts.unread_count
        )?;
        for c in &b.top_catalysts {
            writeln!(
                out,
                "CATALYST\t{}\t+{}d\t{}\t{}",
                sanitize_tsv_cell(&c.date_label),
                c.days_until,
                sanitize_tsv_cell(&c.kind),
                sanitize_tsv_cell(&c.title)
            )?;
        }
        if !summary {
            for r in &b.scorecard.rules {
                let flags = if r.flags.is_empty() {
                    String::new()
                } else {
                    format!("\t[{}]", sanitize_tsv_cell(&r.flags.join(",")))
                };
                writeln!(
                    out,
                    "RULE\tR{}\t{}\t{}{flags}",
                    r.rule,
                    sanitize_tsv_cell(&r.status),
                    sanitize_tsv_cell(&r.title)
                )?;
            }
        }
        for a in &b.alerts.recent {
            writeln!(
                out,
                "ALERT\t{}\t{}\t{}",
                a.severity,
                sanitize_tsv_cell(&a.triggered_at),
                sanitize_tsv_cell(&a.title)
            )?;
        }
        for pr in &b.recent_press_releases {
            let tag = if pr.is_material_pr {
                "MATERIAL"
            } else {
                "INFO"
            };
            writeln!(
                out,
                "PR\t{}\t{}\t{}\t{}",
                pr.date,
                tag,
                sanitize_tsv_cell(&pr.source),
                sanitize_tsv_cell(&pr.title)
            )?;
        }
        if let Some(f) = &b.latest_filing {
            writeln!(
                out,
                "FILING\t{}\t{}\t{}\t{}",
                f.filing_date
                    .map(|d| d.to_string())
                    .unwrap_or_else(|| "?".into()),
                sanitize_tsv_cell(&f.form_type),
                sanitize_tsv_cell(&f.accession_number),
                sanitize_tsv_cell(&f.excerpt)
            )?;
        }
        if let Some(s) = &b.sync_summary {
            for w in &s.warnings {
                writeln!(out, "WARN\t{}", sanitize_tsv_cell(w))?;
            }
        }
        return Ok(());
    }

    let ipo_header = b
        .ipo_status
        .as_ref()
        .map(|s| format!(" [{}]", s.label))
        .unwrap_or_default();
    writeln!(
        out,
        "{} — {} ({}) [{}]{ipo_header} | As of {}",
        b.ticker, b.asset_name, b.exchange, scope, b.as_of
    )?;
    writeln!(
        out,
        "Market   : Price {price_s} | Mkt Cap {mcap_s} | Est EV {ev_s} | Mean PT {pt_s}"
    )?;
    writeln!(
        out,
        "Runway   : Cash {cash_s} | Runway {runway_s}{}",
        b.runway
            .cash_out_date
            .map(|d| format!(" (est. cash-out {d})"))
            .unwrap_or_default()
    )?;
    if !b.runway.post_quarter_financings.is_empty() {
        let items: Vec<String> = b
            .runway
            .post_quarter_financings
            .iter()
            .map(|ev| {
                let d = ev
                    .filing_date
                    .map(|dt| format!("{dt} "))
                    .unwrap_or_default();
                let debt_tag = if ev.adds_debt { " +debt" } else { "" };
                format!("{d}{} {}{debt_tag}", ev.label, format_compact(ev.amount))
            })
            .collect();
        writeln!(out, "Pro-Forma: {}", items.join(" | "))?;
    }
    if let Some(pfw) = b.runway.pre_funded_warrant_shares {
        let fd_str = b
            .runway
            .fully_diluted_shares
            .map(|fd| format!(" → {} FD shares", format_compact(fd)))
            .unwrap_or_default();
        writeln!(
            out,
            "Warrants : {} pre-funded warrants{fd_str}",
            format_compact(pfw)
        )?;
    }
    writeln!(out, "Scorecard: {sc_s} — {}", b.scorecard.verdict)?;
    if !summary && !b.scorecard.rules.is_empty() {
        for r in &b.scorecard.rules {
            let flags = if r.flags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", r.flags.join(", "))
            };
            let ev = r
                .evidence
                .as_deref()
                .map(|e| format!(" — {e}"))
                .unwrap_or_default();
            writeln!(
                out,
                "  R{} {:<11} {}{}{}",
                r.rule, r.status, r.title, flags, ev
            )?;
        }
    }

    let funds_list: Vec<String> = b
        .specialist_13f
        .top_specialists
        .iter()
        .map(|h| format!("{} ({}, {})", h.fund, format_compact(h.value_usd), h.change))
        .collect();
    writeln!(
        out,
        "13F Funds: {} specialist / {} total{}",
        b.specialist_13f.specialist_count,
        b.specialist_13f.total_count,
        if funds_list.is_empty() {
            String::new()
        } else {
            format!(" — {}", funds_list.join(", "))
        }
    )?;

    writeln!(
        out,
        "Forensics: {foren_s} | Recent material 8-Ks: {}",
        b.forensics.material_8k_count
    )?;
    if !summary {
        for cl in &b.forensics.clusters {
            writeln!(out, "  ! {cl}")?;
        }
        for item in &b.forensics.recent_8k_items {
            writeln!(out, "  · {item}")?;
        }
    }

    if b.top_catalysts.is_empty() {
        writeln!(out, "Catalysts: None upcoming cached")?;
    } else {
        writeln!(out, "Catalysts ({}):", b.top_catalysts.len())?;
        for c in &b.top_catalysts {
            writeln!(
                out,
                "  {} (+{}d) [{}] {}",
                c.date_label, c.days_until, c.kind, c.title
            )?;
        }
    }

    if b.alerts.recent.is_empty() {
        writeln!(out, "Alerts   : 0 recent")?;
    } else {
        writeln!(
            out,
            "Alerts   : {} unread / {} recent",
            b.alerts.unread_count, b.alerts.total_recent
        )?;
        for a in &b.alerts.recent {
            let tag = if a.unread { "*" } else { " " };
            writeln!(
                out,
                "  {tag}[{}] {} — {}",
                a.severity, a.triggered_at, a.title
            )?;
        }
    }

    if !b.recent_press_releases.is_empty() {
        let material_count = b
            .recent_press_releases
            .iter()
            .filter(|pr| pr.is_material_pr)
            .count();
        writeln!(
            out,
            "PRs      : {} recent ({material_count} material)",
            b.recent_press_releases.len()
        )?;
        for pr in &b.recent_press_releases {
            let tag = if pr.is_material_pr { "*" } else { " " };
            writeln!(out, "  {tag}[{}] {} — {}", pr.date, pr.source, pr.title)?;
        }
    }

    if let Some(f) = &b.latest_filing {
        writeln!(
            out,
            "Filing   : [{}] {} ({}) {} — {}",
            f.filing_date
                .map(|d| d.to_string())
                .unwrap_or_else(|| "?".into()),
            f.form_type,
            f.doc_role,
            f.accession_number,
            f.excerpt
        )?;
    }

    if let Some(s) = &b.sync_summary
        && !s.warnings.is_empty()
    {
        writeln!(out, "Warnings : {}", s.warnings.join("; "))?;
    }
    Ok(())
}
