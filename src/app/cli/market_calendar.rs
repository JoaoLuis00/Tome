//! CLI handler for market-wide biotech catalyst calendar (`tome catalysts --market`).

use std::io::Write;
use std::str::FromStr;

use chrono::{Duration, Utc};
use serde_json::json;

use crate::app::server::ResearchServices;
use crate::app::server::market_calendar::build_market_catalyst_calendar_from_store;
use crate::app::server::ticker_resolution::{NameTickerLookup, ensure_sec_company_directory_fresh};
use crate::app::storage::Store;
use crate::domain::market_calendar::MarketCatalystStage;
use crate::engine::discovery::trial_hit_to_inflection;
use crate::engine::market_calendar::{MarketCalendarFilter, MarketCalendarScopeFilter};

use super::CliError;
use super::output::{OutputOptions, render_tsv};

pub(super) struct MarketCatalystsCliOptions {
    pub held_only: bool,
    pub days: Option<i64>,
    pub include_all: bool,
    pub stage: Option<String>,
    pub specialist_only: bool,
    pub min_funds: Option<usize>,
    pub fund: Option<String>,
    pub public_only: bool,
    pub search: Option<String>,
    pub sync: bool,
    pub limit: Option<usize>,
    pub summary: bool,
    pub as_json: bool,
}

pub(super) async fn handle_market_catalysts<W: Write>(
    store: &Store,
    research: &ResearchServices,
    opts: MarketCatalystsCliOptions,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    if let Some(d) = opts.days
        && d < 0
    {
        return Err(CliError::InvalidInput(
            "--days must be a non-negative integer".into(),
        ));
    }

    let stage = opts
        .stage
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        .map(MarketCatalystStage::from_str)
        .transpose()
        .map_err(CliError::InvalidInput)?;

    let today = Utc::now().date_naive();

    if opts.sync {
        if let Ok(user_agent) = super::research::resolve_sec_user_agent_cli(store) {
            let dir_updated_at = store.sec_company_directory_updated_at()?;
            if let Ok(Some(rows)) = ensure_sec_company_directory_fresh(
                research.filings.as_ref(),
                dir_updated_at,
                &user_agent,
            )
            .await
            {
                let _ = store.replace_sec_company_directory(&rows, Utc::now());
            }
        }

        let lookup = NameTickerLookup::from_store(store)?;
        let now = Utc::now();

        match research
            .clinical_trials
            .search_trial_inflections(today, 80)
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
            Err(e) => eprintln!("warning: ClinicalTrials.gov Phase 2/3 sync failed: {e}"),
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

        match research
            .press_releases
            .fetch_upcoming_conference_events(today)
            .await
        {
            Ok(mut events) => {
                for ev in &mut events {
                    if ev.ticker.is_none() {
                        ev.ticker = lookup.resolve(None, &ev.company_name);
                    }
                }
                if !events.is_empty() {
                    store.upsert_discovery_conference_batch(&events)?;
                }
            }
            Err(e) => eprintln!("warning: medical conference wire sync failed: {e}"),
        }
    }

    let (from_date, to_date) = match (opts.days, opts.include_all) {
        (Some(d), _) => {
            let end = Duration::try_days(d)
                .and_then(|delta| today.checked_add_signed(delta))
                .ok_or_else(|| CliError::InvalidInput("--days value is out of range".into()))?;
            (None, Some(end))
        }
        (None, false) => {
            let end = Duration::try_days(180)
                .and_then(|delta| today.checked_add_signed(delta))
                .ok_or_else(|| CliError::InvalidInput("--days value is out of range".into()))?;
            (None, Some(end))
        }
        (None, true) => (None, None),
    };

    let scope = if opts.held_only {
        MarketCalendarScopeFilter::Held
    } else {
        MarketCalendarScopeFilter::Market
    };
    let min_specialist_funds = opts.min_funds.unwrap_or(usize::from(opts.specialist_only));

    let filter = MarketCalendarFilter {
        scope,
        stage,
        catalyst_type: None,
        from_date,
        to_date,
        min_specialist_funds,
        fund_name: opts.fund,
        public_only: opts.public_only,
        include_resolved: opts.include_all,
        query: opts.search,
        limit: opts.limit,
    };

    let resp = build_market_catalyst_calendar_from_store(store, today, &filter)
        .map_err(|e| CliError::InvalidInput(e.to_string()))?;

    if opts.as_json {
        if opts.summary {
            let slim = json!({
                "as_of": resp.as_of,
                "counts": resp.counts,
                "events": resp.events.iter().map(|e| json!({
                    "date": e.date_label,
                    "target_date": e.target_date,
                    "days_until": e.days_until,
                    "ticker": e.ticker,
                    "company": e.company_name,
                    "scope": e.scope.as_str(),
                    "stage": e.stage.as_str(),
                    "source": e.source.as_str(),
                    "conference": e.conference_name,
                    "nct_id": e.nct_id,
                    "specialist_funds": e.specialist_funds,
                    "title": e.title,
                })).collect::<Vec<_>>(),
            });
            output.write_json(out, &slim)?;
        } else {
            output.write_json(out, &resp)?;
        }
        return Ok(());
    }

    if resp.events.is_empty() {
        writeln!(out, "No matching market-wide catalysts found.")?;
        return Ok(());
    }

    if output.compact {
        let tsv_rows: Vec<Vec<String>> = resp
            .events
            .iter()
            .map(|e| {
                let countdown = format_countdown(e.days_until);
                let ticker = e.ticker.as_deref().unwrap_or("—").to_string();
                let funds = if e.specialist_fund_count == 0 {
                    "—".to_string()
                } else {
                    format!(
                        "{} ({})",
                        e.specialist_fund_count,
                        e.specialist_funds.join(",")
                    )
                };
                vec![
                    e.date_label.clone(),
                    countdown,
                    ticker,
                    e.scope.as_str().to_ascii_uppercase(),
                    e.stage.as_str().to_string(),
                    funds,
                    e.title.clone(),
                ]
            })
            .collect();
        write!(
            out,
            "{}",
            render_tsv(
                &["DATE", "IN", "TICKER", "SCOPE", "STAGE", "FUNDS", "TITLE"],
                &tsv_rows
            )
        )?;
        return Ok(());
    }

    writeln!(
        out,
        "Market-Wide Biotech Catalyst Calendar ({} events · PDUFA {} · P3 {} · P2 {} · Conf {} · Specialist-Backed {})",
        resp.counts.total,
        resp.counts.fda_regulatory,
        resp.counts.phase3,
        resp.counts.phase2,
        resp.counts.conference,
        resp.counts.specialist_backed,
    )?;
    writeln!(
        out,
        "{:<12} {:>7} {:<8} {:<7} {:<11} {:<20} TITLE",
        "DATE/WINDOW", "IN", "TICKER", "SCOPE", "STAGE", "SPECIALISTS"
    )?;
    writeln!(out, "{}", "-".repeat(104))?;
    for e in &resp.events {
        let countdown = format_countdown(e.days_until);
        let ticker = e.ticker.as_deref().unwrap_or("—");
        let funds = if e.specialist_fund_count == 0 {
            "—".to_string()
        } else {
            let preview: Vec<&str> = e
                .specialist_funds
                .iter()
                .take(2)
                .map(String::as_str)
                .collect();
            let suffix = if e.specialist_fund_count > 2 {
                format!(" +{}", e.specialist_fund_count - 2)
            } else {
                String::new()
            };
            format!(
                "{} ({}{})",
                e.specialist_fund_count,
                preview.join(", "),
                suffix
            )
        };
        let stage_tag = e
            .conference_name
            .as_deref()
            .unwrap_or_else(|| e.stage.as_str());
        writeln!(
            out,
            "{:<12} {:>7} {:<8} {:<7} {:<11} {:<20} {}",
            e.date_label,
            countdown,
            ticker,
            e.scope.as_str().to_ascii_uppercase(),
            truncate_cell(stage_tag, 11),
            truncate_cell(&funds, 20),
            e.title,
        )?;
    }
    Ok(())
}

fn format_countdown(days: i64) -> String {
    if days == 0 {
        "today".to_string()
    } else if days > 0 {
        format!("+{days}d")
    } else {
        format!("{days}d")
    }
}

fn truncate_cell(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
