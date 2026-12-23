//! CLI handlers for `tome funds` (list, add, sync, consensus).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;

use chrono::{NaiveDate, Utc};
use rust_decimal::{Decimal, dec};
use serde::Serialize;

use super::CliError;
use super::args::FundsCommand;
use super::output::{OutputOptions, render_tsv};
use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::funds::{
    Fund13fFiling, Fund13fHolding, FundCategory, TrackedFund, normalize_cusip,
};
use crate::domain::research::normalize_sec_cik;
use crate::engine::alerts::{evaluate_fund_13f_alert, policy_map};
use crate::engine::funds::{
    FundLatestQuarter, compute_fund_quarter_diff, compute_smart_money_consensus,
    resolve_effective_quarter_holdings,
};
use crate::ids::{AssetId, TrackedFundId};
use crate::research_data::ResearchDataError;

const KEY_SEC_USER_AGENT: &str = "sec_user_agent";
const ENV_SEC_USER_AGENT: &str = "TOME_SEC_USER_AGENT";
const KEY_OPENFIGI_API_KEY: &str = "openfigi_api_key";
const ENV_OPENFIGI_API_KEY: &str = "TOME_OPENFIGI_API_KEY";

#[derive(Serialize)]
struct TrackedFundListJsonItem {
    #[serde(flatten)]
    fund: TrackedFund,
    filing_count: usize,
    latest_period: Option<NaiveDate>,
}

#[derive(Serialize)]
struct FundSyncJsonItem {
    fund_id: TrackedFundId,
    short_name: String,
    cik: String,
    filings_synced: usize,
    quarters_synced: usize,
    holdings_saved: usize,
    cusips_resolved: usize,
    unmapped_cusips: usize,
    alerts_created: usize,
    cusip_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub(super) async fn handle_funds<W: Write>(
    action: FundsCommand,
    store: &Store,
    services: &ResearchServices,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    match action {
        FundsCommand::List { limit, json } => handle_list(store, limit, json, output, out),
        FundsCommand::Add {
            cik,
            name,
            short_name,
            category,
        } => handle_add(store, &cik, &name, short_name.as_deref(), &category, out),
        FundsCommand::Sync {
            fund,
            quarters,
            json,
        } => {
            handle_sync(
                store,
                services,
                fund.as_deref(),
                quarters,
                json,
                output,
                out,
            )
            .await
        }
        FundsCommand::Consensus {
            limit,
            all_legs,
            summary,
            json,
        } => handle_consensus(store, limit, !all_legs, summary, json, output, out),
    }
}

fn handle_list<W: Write>(
    store: &Store,
    limit: Option<usize>,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let mut funds = store.list_tracked_funds()?;
    if let Some(lim) = limit
        && lim > 0
        && funds.len() > lim
    {
        funds.truncate(lim);
    }
    let filings = store.list_all_fund_13f_filings()?;

    let mut latest_period: HashMap<TrackedFundId, NaiveDate> = HashMap::new();
    let mut filing_count: HashMap<TrackedFundId, usize> = HashMap::new();
    for f in filings {
        *filing_count.entry(f.fund_id).or_insert(0) += 1;
        latest_period
            .entry(f.fund_id)
            .and_modify(|p| {
                if f.period_of_report > *p {
                    *p = f.period_of_report;
                }
            })
            .or_insert(f.period_of_report);
    }

    if as_json {
        let items: Vec<TrackedFundListJsonItem> = funds
            .into_iter()
            .map(|fund| {
                let count = filing_count.get(&fund.id).copied().unwrap_or(0);
                let period = latest_period.get(&fund.id).copied();
                TrackedFundListJsonItem {
                    fund,
                    filing_count: count,
                    latest_period: period,
                }
            })
            .collect();
        return output.write_json(out, &items);
    }

    if funds.is_empty() {
        writeln!(out, "No tracked funds.")?;
        return Ok(());
    }

    if output.compact {
        let rows: Vec<Vec<String>> = funds
            .into_iter()
            .map(|f| {
                let count = filing_count.get(&f.id).copied().unwrap_or(0);
                let period = latest_period
                    .get(&f.id)
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "—".into());
                vec![
                    f.short_name,
                    f.cik,
                    f.category.as_str().to_string(),
                    if f.enabled { "yes".into() } else { "no".into() },
                    count.to_string(),
                    period,
                    f.name,
                ]
            })
            .collect();
        write!(
            out,
            "{}",
            render_tsv(
                &[
                    "SHORT_NAME",
                    "CIK",
                    "CATEGORY",
                    "ENABLED",
                    "FILINGS",
                    "LATEST_QTR",
                    "NAME"
                ],
                &rows
            )
        )?;
        return Ok(());
    }

    writeln!(
        out,
        "{:<14} {:<12} {:<20} {:<8} {:>7} {:<12} NAME",
        "SHORT NAME", "CIK", "CATEGORY", "ENABLED", "FILINGS", "LATEST QTR"
    )?;
    writeln!(out, "{}", "-".repeat(102))?;
    for f in funds {
        let count = filing_count.get(&f.id).copied().unwrap_or(0);
        let period = latest_period
            .get(&f.id)
            .map(ToString::to_string)
            .unwrap_or_else(|| "—".into());
        writeln!(
            out,
            "{:<14} {:<12} {:<20} {:<8} {:>7} {:<12} {}",
            f.short_name,
            f.cik,
            f.category.as_str(),
            if f.enabled { "yes" } else { "no" },
            count,
            period,
            f.name
        )?;
    }
    Ok(())
}

fn handle_add<W: Write>(
    store: &Store,
    raw_cik: &str,
    name: &str,
    short_name: Option<&str>,
    category_raw: &str,
    out: &mut W,
) -> Result<(), CliError> {
    let cik = normalize_sec_cik(raw_cik).map_err(CliError::InvalidInput)?;
    let name_trimmed = name.trim();
    if name_trimmed.is_empty() {
        return Err(CliError::InvalidInput("fund name cannot be empty".into()));
    }
    let category = category_raw
        .parse::<FundCategory>()
        .map_err(CliError::InvalidInput)?;
    if store.get_tracked_fund_by_cik(&cik)?.is_some() {
        return Err(CliError::InvalidInput(format!(
            "fund with CIK {cik} is already tracked"
        )));
    }
    let short = short_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(name_trimmed)
        .to_string();

    let fund = TrackedFund {
        id: TrackedFundId::new(),
        cik: cik.clone(),
        name: name_trimmed.to_string(),
        short_name: short.clone(),
        category,
        enabled: true,
        created_at: Utc::now(),
    };
    store.create_tracked_fund(&fund)?;
    writeln!(out, "Added tracked fund {short} (CIK {cik})")?;
    Ok(())
}

async fn handle_sync<W: Write>(
    store: &Store,
    services: &ResearchServices,
    fund_query: Option<&str>,
    quarters: usize,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let max_quarters = quarters.clamp(1, 8);
    let ua = resolve_sec_user_agent(store)?;
    let openfigi_key = resolve_openfigi_key(store)?;

    let single_target = fund_query.is_some();
    let targets: Vec<TrackedFund> = match fund_query {
        Some(q) => {
            let matches = store.find_tracked_funds_matching(q)?;
            match matches.len() {
                0 => {
                    return Err(CliError::InvalidInput(format!(
                        "tracked fund matching '{q}' not found"
                    )));
                }
                1 => matches,
                _ => {
                    let labels: Vec<String> = matches
                        .iter()
                        .map(|f| format!("{} ({})", f.short_name, f.cik))
                        .collect();
                    return Err(CliError::InvalidInput(format!(
                        "ambiguous fund query '{q}': matches {}. Specify an exact short name or CIK.",
                        labels.join(", ")
                    )));
                }
            }
        }
        None => store
            .list_tracked_funds()?
            .into_iter()
            .filter(|f| f.enabled)
            .collect(),
    };

    if targets.is_empty() {
        if as_json {
            writeln!(out, "[]")?;
        } else {
            writeln!(out, "No enabled tracked funds to sync.")?;
        }
        return Ok(());
    }

    let mut assets = store.list_assets()?;
    assets.sort_by(|a, b| {
        let a_us = !matches!(
            a.exchange().trim().to_ascii_uppercase().as_str(),
            "NASDAQ" | "NYSE" | "AMEX" | "NYSE ARCA" | "BATS" | "US"
        );
        let b_us = !matches!(
            b.exchange().trim().to_ascii_uppercase().as_str(),
            "NASDAQ" | "NYSE" | "AMEX" | "NYSE ARCA" | "BATS" | "US"
        );
        a_us.cmp(&b_us).then_with(|| a.id().cmp(&b.id()))
    });
    let mut ticker_to_asset: HashMap<String, AssetId> = HashMap::with_capacity(assets.len());
    for a in assets {
        ticker_to_asset
            .entry(a.ticker().as_str().to_ascii_uppercase())
            .or_insert_with(|| a.id());
    }

    let target_count = targets.len();
    let mut summaries = Vec::with_capacity(target_count);
    let mut succeeded = 0_usize;
    let mut first_error: Option<ResearchDataError> = None;

    for fund in targets {
        let existing_cusips = store.list_all_cusip_mappings()?;
        let existing_filings = store.list_fund_13f_filings(fund.id)?;
        let known_accessions: HashSet<String> = existing_filings
            .iter()
            .map(|f| f.accession_number.clone())
            .collect();
        let was_first_sync = known_accessions.is_empty();
        let prev_max_period = existing_filings.iter().map(|f| f.period_of_report).max();
        let existing_ids: Vec<_> = existing_filings.iter().map(|f| f.id).collect();
        let existing_holdings = store.list_fund_13f_holdings_for_filings(&existing_ids)?;
        let mut cached_cusips: HashMap<String, Decimal> = HashMap::new();
        for rows in existing_holdings.values() {
            for h in rows {
                cached_cusips
                    .entry(h.cusip.clone())
                    .and_modify(|v| {
                        if h.value_usd > *v {
                            *v = h.value_usd;
                        }
                    })
                    .or_insert(h.value_usd);
            }
        }

        let fetched = match services
            .institutional_holdings
            .fetch_13f_filings(&fund.cik, max_quarters, &known_accessions, &ua)
            .await
        {
            Ok(f) => f,
            Err(err) if single_target => return Err(CliError::Research(err)),
            Err(err) => {
                let err_msg = err.to_string();
                if first_error.is_none() {
                    first_error = Some(err);
                }
                summaries.push(FundSyncJsonItem {
                    fund_id: fund.id,
                    short_name: fund.short_name,
                    cik: fund.cik,
                    filings_synced: 0,
                    quarters_synced: 0,
                    holdings_saved: 0,
                    cusips_resolved: 0,
                    unmapped_cusips: 0,
                    alerts_created: 0,
                    cusip_warning: None,
                    error: Some(err_msg),
                });
                continue;
            }
        };

        let mut cusip_max_val: HashMap<String, Decimal> = HashMap::new();
        let mut all_fund_cusips: HashSet<String> = cached_cusips.keys().cloned().collect();
        for (cusip, val) in &cached_cusips {
            if !existing_cusips.contains_key(cusip) {
                cusip_max_val.insert(cusip.clone(), *val);
            }
        }
        let mut holdings_saved = 0_usize;
        let mut periods = HashSet::new();
        for f in &fetched {
            periods.insert(f.period_of_report);
            holdings_saved += f.holdings.len();
            for h in &f.holdings {
                let norm = normalize_cusip(&h.cusip).unwrap_or_else(|_| h.cusip.clone());
                all_fund_cusips.insert(norm.clone());
                if !existing_cusips.contains_key(&norm) {
                    cusip_max_val
                        .entry(norm)
                        .and_modify(|v| {
                            if h.value_usd > *v {
                                *v = h.value_usd;
                            }
                        })
                        .or_insert(h.value_usd);
                }
            }
        }
        let mut uncached: Vec<(String, Decimal)> = cusip_max_val.into_iter().collect();
        uncached.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let to_resolve: Vec<String> = uncached.into_iter().map(|(c, _)| c).collect();

        let (resolved, cusip_warning) = if to_resolve.is_empty() {
            (Vec::new(), None)
        } else {
            match services
                .institutional_holdings
                .resolve_cusips(&to_resolve, openfigi_key.as_deref())
                .await
            {
                Ok(m) => {
                    let warn = if m.len() < to_resolve.len() {
                        Some(format!(
                            "OpenFIGI processed {} of {} uncached CUSIPs (batch/rate cap reached)",
                            m.len(),
                            to_resolve.len()
                        ))
                    } else {
                        None
                    };
                    (m, warn)
                }
                Err(e) => (Vec::new(), Some(format!("OpenFIGI skipped: {e}"))),
            }
        };

        let cusips_resolved = resolved.iter().filter(|m| m.ticker.is_some()).count();
        if !resolved.is_empty() {
            store.upsert_cusip_mappings(&resolved, true)?;
        }
        let updated_cusips = store.list_all_cusip_mappings()?;
        let filings_synced = if fetched.is_empty() {
            0
        } else {
            store.save_fund_13f_filings(fund.id, &fetched, &updated_cusips, &ticker_to_asset)?
        };
        if !fetched.is_empty() || !resolved.is_empty() {
            store.relink_fund_holding_assets()?;
        }

        let mut alerts_created = 0_usize;
        if !was_first_sync && filings_synced > 0 && fund.enabled {
            let policies = policy_map(&store.list_alert_policies()?);
            let now = Utc::now();
            let all_fund_filings = store.list_fund_13f_filings(fund.id)?;
            let cands: Vec<_> = all_fund_filings
                .iter()
                .filter(|f| !known_accessions.contains(&f.accession_number))
                .filter(|f| prev_max_period.is_none_or(|max_p| f.period_of_report >= max_p))
                .filter_map(|f| evaluate_fund_13f_alert(&fund, f, &policies, now))
                .collect();
            alerts_created = store.insert_alerts_deduped(&cands)?.len();
        }

        let unmapped_cusips = all_fund_cusips
            .iter()
            .filter(|c| {
                updated_cusips
                    .get(c.as_str())
                    .and_then(|m| m.ticker.as_ref())
                    .is_none()
            })
            .count();

        succeeded += 1;
        summaries.push(FundSyncJsonItem {
            fund_id: fund.id,
            short_name: fund.short_name,
            cik: fund.cik,
            filings_synced,
            quarters_synced: periods.len(),
            holdings_saved,
            cusips_resolved,
            unmapped_cusips,
            alerts_created,
            cusip_warning,
            error: None,
        });
    }

    if as_json {
        output.write_json(out, &summaries)?;
    } else {
        for item in &summaries {
            if let Some(ref err) = item.error {
                writeln!(
                    out,
                    "{:<14} (CIK {}) — ERROR: {err}",
                    item.short_name, item.cik
                )?;
                continue;
            }
            let alerts_suffix = if item.alerts_created > 0 {
                format!(", {} new alerts", item.alerts_created)
            } else {
                String::new()
            };
            writeln!(
                out,
                "{:<14} (CIK {}) — {} filings ({} quarters), {} holdings, {} CUSIPs mapped{alerts_suffix}",
                item.short_name,
                item.cik,
                item.filings_synced,
                item.quarters_synced,
                item.holdings_saved,
                item.cusips_resolved
            )?;
            if let Some(ref warn) = item.cusip_warning {
                writeln!(out, "  warning: {warn}")?;
            }
        }
    }

    if succeeded == 0
        && let Some(err) = first_error
    {
        return Err(CliError::Research(err));
    }
    Ok(())
}

#[derive(Serialize)]
struct ConsensusSummaryRow {
    ticker: Option<String>,
    cusip: String,
    issuer_name: String,
    holders_count: usize,
    new_count: usize,
    added_count: usize,
    trimmed_count: usize,
    #[serde(with = "rust_decimal::serde::str")]
    total_value_usd: Decimal,
    #[serde(skip_serializing_if = "Option::is_none")]
    ipo_status: Option<crate::domain::research::IpoStatus>,
    funds: Vec<String>,
}

fn handle_consensus<W: Write>(
    store: &Store,
    limit: usize,
    equity_only: bool,
    summary: bool,
    as_json: bool,
    output: &OutputOptions,
    out: &mut W,
) -> Result<(), CliError> {
    let funds = store.list_tracked_funds()?;
    let all_filings = store.list_all_fund_13f_filings()?;

    let mut filings_by_fund: HashMap<TrackedFundId, Vec<Fund13fFiling>> = HashMap::new();
    for f in all_filings {
        filings_by_fund.entry(f.fund_id).or_default().push(f);
    }

    type PeriodBatch = (NaiveDate, Vec<Fund13fFiling>);

    let mut needed_ids = Vec::new();
    let mut selected: HashMap<TrackedFundId, (PeriodBatch, Option<PeriodBatch>)> = HashMap::new();

    for fund in &funds {
        if !fund.enabled {
            continue;
        }
        let Some(list) = filings_by_fund.get(&fund.id) else {
            continue;
        };
        let mut by_period: BTreeMap<NaiveDate, Vec<Fund13fFiling>> = BTreeMap::new();
        for f in list {
            by_period
                .entry(f.period_of_report)
                .or_default()
                .push(f.clone());
        }
        let mut desc: Vec<PeriodBatch> = by_period.into_iter().rev().collect();
        if desc.is_empty() {
            continue;
        }
        let cur_batch = desc.remove(0);
        needed_ids.extend(cur_batch.1.iter().map(|f| f.id));
        let prior = if !desc.is_empty() {
            let p_batch = desc.remove(0);
            needed_ids.extend(p_batch.1.iter().map(|f| f.id));
            Some(p_batch)
        } else {
            None
        };
        selected.insert(fund.id, (cur_batch, prior));
    }

    let holdings_map = store.list_fund_13f_holdings_for_filings(&needed_ids)?;
    let cusip_map = store.list_all_cusip_mappings()?;
    let assets = store.list_assets()?;
    let mut ticker_to_asset = HashMap::with_capacity(assets.len());
    for a in assets {
        ticker_to_asset
            .entry(a.ticker().as_str().to_ascii_uppercase())
            .or_insert_with(|| a.id());
    }

    let mut computed = Vec::new();
    for fund in &funds {
        let Some(((cur_p, cur_f), prior_opt)) = selected.get(&fund.id) else {
            continue;
        };
        let cur_pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = cur_f
            .iter()
            .map(|f| (f, holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[])))
            .collect();
        let Some((f_date, cur_eff)) = resolve_effective_quarter_holdings(&cur_pairs) else {
            continue;
        };
        let (prior_p, prior_eff) = match prior_opt {
            Some((pp, pf)) => {
                let p_pairs: Vec<(&Fund13fFiling, &[Fund13fHolding])> = pf
                    .iter()
                    .map(|f| (f, holdings_map.get(&f.id).map(Vec::as_slice).unwrap_or(&[])))
                    .collect();
                (
                    Some(*pp),
                    resolve_effective_quarter_holdings(&p_pairs).map(|(_, h)| h),
                )
            }
            None => (None, None),
        };
        let summary = compute_fund_quarter_diff(
            *cur_p,
            f_date,
            &cur_eff,
            prior_p,
            prior_eff.as_deref(),
            &cusip_map,
            &ticker_to_asset,
        );
        computed.push((fund, summary));
    }

    let refs: Vec<FundLatestQuarter<'_>> = computed
        .iter()
        .map(|(fund, summary)| FundLatestQuarter { fund, summary })
        .collect();
    let mut rows = compute_smart_money_consensus(&refs, equity_only);
    if let Ok(ipo_ctx) = crate::app::server::IpoContext::load(store) {
        let today = Utc::now().date_naive();
        let spec_ids: HashSet<TrackedFundId> = funds
            .iter()
            .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
            .map(|f| f.id)
            .collect();
        if let Ok(ipo_map) = ipo_ctx.build_lookup_for_consensus(store, &rows, &spec_ids, today) {
            for r in &mut rows {
                r.ipo_status = r
                    .ticker
                    .as_deref()
                    .and_then(|t| ipo_map.get(&t.trim().to_ascii_uppercase()).cloned())
                    .or_else(|| ipo_map.get(&r.cusip.to_ascii_uppercase()).cloned());
            }
        }
    }
    if limit > 0 && rows.len() > limit {
        rows.truncate(limit);
    }

    if as_json {
        if summary {
            let slim: Vec<ConsensusSummaryRow> = rows
                .into_iter()
                .map(|r| ConsensusSummaryRow {
                    ticker: r.ticker,
                    cusip: r.cusip,
                    issuer_name: r.issuer_name,
                    holders_count: r.holders_count,
                    new_count: r.new_count,
                    added_count: r.added_count,
                    trimmed_count: r.trimmed_count,
                    total_value_usd: r.total_value_usd,
                    ipo_status: r.ipo_status,
                    funds: r.funds.into_iter().map(|f| f.short_name).collect(),
                })
                .collect();
            return output.write_json(out, &slim);
        }
        return output.write_json(out, &rows);
    }

    if rows.is_empty() {
        writeln!(
            out,
            "No synced 13F holdings yet. Run `tome funds sync` first."
        )?;
        return Ok(());
    }

    if output.compact {
        let tsv_rows: Vec<Vec<String>> = rows
            .into_iter()
            .map(|r| {
                let sym = r.ticker.unwrap_or(r.cusip);
                let fund_list: Vec<String> = r.funds.into_iter().map(|f| f.short_name).collect();
                let ipo_tag = r
                    .ipo_status
                    .as_ref()
                    .map(|s| s.label.clone())
                    .unwrap_or_default();
                let new_cell = if r
                    .ipo_status
                    .as_ref()
                    .is_some_and(|s| s.is_ipo_debut_quarter)
                {
                    format!("{}*", r.new_count)
                } else {
                    r.new_count.to_string()
                };
                vec![
                    sym,
                    r.holders_count.to_string(),
                    new_cell,
                    r.added_count.to_string(),
                    r.trimmed_count.to_string(),
                    format_compact_usd(r.total_value_usd),
                    truncate(&r.issuer_name, 26),
                    ipo_tag,
                    fund_list.join(","),
                ]
            })
            .collect();
        write!(
            out,
            "{}",
            render_tsv(
                &[
                    "TICKER",
                    "FUNDS",
                    "NEW",
                    "ADD",
                    "TRIM",
                    "VALUE_USD",
                    "ISSUER",
                    "IPO",
                    "FUND_NAMES"
                ],
                &tsv_rows
            )
        )?;
        return Ok(());
    }

    writeln!(
        out,
        "{:<10} {:>5} {:>4} {:>4} {:>4} {:>12} {:<28} FUNDS",
        "TICKER", "FUNDS", "NEW", "ADD", "TRIM", "VALUE ($)", "ISSUER"
    )?;
    writeln!(out, "{}", "-".repeat(96))?;
    for r in rows {
        let sym = r.ticker.as_deref().unwrap_or(&r.cusip);
        let issuer = truncate(&r.issuer_name, 26);
        let fund_list: Vec<&str> = r.funds.iter().map(|f| f.short_name.as_str()).collect();
        let ipo_suffix = r
            .ipo_status
            .as_ref()
            .map(|s| {
                if s.is_ipo_debut_quarter {
                    format!(" [{} · IPO debut]", s.label)
                } else {
                    format!(" [{}]", s.label)
                }
            })
            .unwrap_or_default();
        let new_str = if r
            .ipo_status
            .as_ref()
            .is_some_and(|s| s.is_ipo_debut_quarter)
        {
            format!("{}*", r.new_count)
        } else {
            r.new_count.to_string()
        };
        writeln!(
            out,
            "{:<10} {:>5} {:>4} {:>4} {:>4} {:>12} {:<28} {}{}",
            sym,
            r.holders_count,
            new_str,
            r.added_count,
            r.trimmed_count,
            format_compact_usd(r.total_value_usd),
            issuer,
            fund_list.join(", "),
            ipo_suffix,
        )?;
    }
    Ok(())
}

fn resolve_sec_user_agent(store: &Store) -> Result<String, CliError> {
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

fn resolve_openfigi_key(store: &Store) -> Result<Option<String>, CliError> {
    if let Ok(env_val) = std::env::var(ENV_OPENFIGI_API_KEY) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    if let Some(db_val) = store.get_setting(KEY_OPENFIGI_API_KEY)? {
        let trimmed = db_val.trim();
        if !trimmed.is_empty() {
            return Ok(Some(trimmed.to_string()));
        }
    }
    Ok(None)
}

fn format_compact_usd(v: Decimal) -> String {
    let abs = v.abs();
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if abs >= dec!(1_000_000_000) {
        format!("{sign}${:.2}B", (abs / dec!(1_000_000_000)).round_dp(2))
    } else if abs >= dec!(1_000_000) {
        format!("{sign}${:.1}M", (abs / dec!(1_000_000)).round_dp(1))
    } else if abs >= dec!(1_000) {
        format!("{sign}${:.1}K", (abs / dec!(1_000)).round_dp(1))
    } else {
        format!("{sign}${abs}")
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
