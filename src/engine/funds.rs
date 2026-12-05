//! Pure, zero-I/O `Decimal` calculations for SEC Form 13F-HR specialist hedge fund
//! tracking: amendment resolution, quarter-over-quarter position diffs, per-ticker
//! tracked fund ownership, and cross-fund smart money consensus.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::domain::funds::{
    AmendmentType, ConsensusFundBrief, CusipTickerMapping, Fund13fFiling, Fund13fHolding,
    FundHoldingDiff, FundPositionAction, FundQuarterSummary, PutCall, SmartMoneyConsensusRow,
    TickerFundOwnershipRow, TickerFundOwnershipSummary, TrackedFund,
};
use crate::ids::{AssetId, TrackedFundId};

const HUNDRED: Decimal = Decimal::from_parts(100, 0, 0, false, 0);

/// Resolve a fund's effective holdings for a single `period_of_report` by replaying
/// the base `13F-HR` and any `13F-HR/A` amendments chronologically:
/// - `Restatement` replaces the entire quarter's holdings.
/// - `NewHoldings` merges additional rows on top of existing holdings (summing duplicate `(cusip, put_call)`).
///
/// Returns `(latest_filing_date, effective_holdings)`.
pub fn resolve_effective_quarter_holdings(
    filings: &[(&Fund13fFiling, &[Fund13fHolding])],
) -> Option<(NaiveDate, Vec<Fund13fHolding>)> {
    if filings.is_empty() {
        return None;
    }

    let mut ordered: Vec<(&Fund13fFiling, &[Fund13fHolding])> = filings.to_vec();
    ordered.sort_by(|(a, _), (b, _)| {
        a.filing_date
            .cmp(&b.filing_date)
            .then_with(|| a.is_amendment.cmp(&b.is_amendment))
            .then_with(|| a.accession_number.cmp(&b.accession_number))
    });

    let mut latest_filing_date = ordered[0].0.filing_date;
    let mut map: BTreeMap<(String, PutCall), Fund13fHolding> = BTreeMap::new();

    for (filing, holdings) in ordered {
        if filing.filing_date > latest_filing_date {
            latest_filing_date = filing.filing_date;
        }

        // Skip empty amendments (e.g. cover-page-only amendments) so they never wipe base holdings.
        if filing.is_amendment && holdings.is_empty() && !map.is_empty() {
            continue;
        }

        let is_merge =
            filing.is_amendment && filing.amendment_type == Some(AmendmentType::NewHoldings);
        if !is_merge {
            map.clear();
        }

        for h in holdings {
            let key = (h.cusip.clone(), h.put_call);
            if is_merge {
                map.entry(key)
                    .and_modify(|existing| {
                        existing.shares += h.shares;
                        existing.value_usd += h.value_usd;
                        if existing.asset_id.is_none() {
                            existing.asset_id = h.asset_id;
                        }
                    })
                    .or_insert_with(|| h.clone());
            } else {
                map.insert(key, h.clone());
            }
        }
    }

    Some((latest_filing_date, map.into_values().collect()))
}

fn aggregate_holdings_by_key(
    holdings: &[Fund13fHolding],
) -> BTreeMap<(String, PutCall), Fund13fHolding> {
    let mut map: BTreeMap<(String, PutCall), Fund13fHolding> = BTreeMap::new();
    for h in holdings {
        let key = (h.cusip.clone(), h.put_call);
        map.entry(key)
            .and_modify(|existing| {
                existing.shares += h.shares;
                existing.value_usd += h.value_usd;
                if existing.issuer_name.is_empty() && !h.issuer_name.is_empty() {
                    existing.issuer_name = h.issuer_name.clone();
                }
                if existing.title_of_class.is_empty() && !h.title_of_class.is_empty() {
                    existing.title_of_class = h.title_of_class.clone();
                }
                if existing.asset_id.is_none() {
                    existing.asset_id = h.asset_id;
                }
            })
            .or_insert_with(|| h.clone());
    }
    map
}

fn checked_pct(numerator: Decimal, denominator: Decimal, dp: u32) -> Option<Decimal> {
    if denominator <= Decimal::ZERO {
        return None;
    }
    numerator
        .checked_div(denominator)
        .and_then(|r| r.checked_mul(HUNDRED))
        .map(|p| p.round_dp(dp))
}

fn classify_position_action(
    has_prior: bool,
    cur_active: bool,
    prev_active: bool,
    shares: Decimal,
    prior_shares: Decimal,
    value_usd: Decimal,
    prior_value_usd: Decimal,
) -> FundPositionAction {
    if !has_prior {
        // Without a prior quarter to compare against, treat active rows as Unchanged
        // rather than falsely marking every single holding as a brand-new buy.
        FundPositionAction::Unchanged
    } else if !prev_active && cur_active {
        FundPositionAction::New
    } else if prev_active && !cur_active {
        FundPositionAction::Exited
    } else if shares > prior_shares {
        FundPositionAction::Added
    } else if shares < prior_shares {
        FundPositionAction::Trimmed
    } else if shares.is_zero() && cur_active && prev_active {
        if value_usd > prior_value_usd {
            FundPositionAction::Added
        } else if value_usd < prior_value_usd {
            FundPositionAction::Trimmed
        } else {
            FundPositionAction::Unchanged
        }
    } else {
        FundPositionAction::Unchanged
    }
}

/// Compute a fund's quarterly holdings & QoQ variance comparing `current` against
/// optional `prior` holdings, resolving tickers/assets via `cusip_map` and `ticker_to_asset`.
pub fn compute_fund_quarter_diff(
    period_of_report: NaiveDate,
    filing_date: NaiveDate,
    current_holdings: &[Fund13fHolding],
    prior_period_of_report: Option<NaiveDate>,
    prior_holdings: Option<&[Fund13fHolding]>,
    cusip_map: &HashMap<String, CusipTickerMapping>,
    ticker_to_asset: &HashMap<String, AssetId>,
) -> FundQuarterSummary {
    let current_map = aggregate_holdings_by_key(current_holdings);
    let prior_map = prior_holdings
        .map(aggregate_holdings_by_key)
        .unwrap_or_default();

    let total_value_usd: Decimal = current_map.values().map(|h| h.value_usd).sum();
    let prior_total_value_usd =
        prior_holdings.map(|_| prior_map.values().map(|h| h.value_usd).sum::<Decimal>());

    let mut all_keys: Vec<(String, PutCall)> = current_map.keys().cloned().collect();
    for k in prior_map.keys() {
        if !current_map.contains_key(k) {
            all_keys.push(k.clone());
        }
    }

    let has_prior = prior_holdings.is_some();
    let mut diffs = Vec::with_capacity(all_keys.len());
    let mut new_count = 0_usize;
    let mut added_count = 0_usize;
    let mut unchanged_count = 0_usize;
    let mut trimmed_count = 0_usize;
    let mut exited_count = 0_usize;

    for key in all_keys {
        let cur = current_map.get(&key);
        let prev = prior_map.get(&key);

        let (cusip, put_call) = key;
        let issuer_name = cur
            .map(|h| h.issuer_name.clone())
            .or_else(|| prev.map(|h| h.issuer_name.clone()))
            .unwrap_or_default();
        let title_of_class = cur
            .map(|h| h.title_of_class.clone())
            .or_else(|| prev.map(|h| h.title_of_class.clone()))
            .unwrap_or_default();

        let mapping = cusip_map.get(&cusip);
        let ticker = mapping.and_then(|m| m.ticker.clone());
        let exchange = mapping.and_then(|m| m.exchange.clone());
        // Prefer live CUSIP mapping resolution when an entry exists (so cleared/edited
        // overrides immediately reflect without waiting on stale stored `asset_id`s).
        let asset_id = match mapping {
            Some(_) => ticker
                .as_ref()
                .and_then(|t| ticker_to_asset.get(&t.trim().to_ascii_uppercase()).copied()),
            None => cur
                .and_then(|h| h.asset_id)
                .or_else(|| prev.and_then(|h| h.asset_id)),
        };

        let shares = cur.map(|h| h.shares).unwrap_or(Decimal::ZERO);
        let prior_shares = prev.map(|h| h.shares).unwrap_or(Decimal::ZERO);
        let share_delta = shares - prior_shares;

        let value_usd = cur.map(|h| h.value_usd).unwrap_or(Decimal::ZERO);
        let prior_value_usd = prev.map(|h| h.value_usd).unwrap_or(Decimal::ZERO);
        let value_delta_usd = value_usd - prior_value_usd;

        let portfolio_weight_pct = if total_value_usd > Decimal::ZERO && value_usd > Decimal::ZERO {
            checked_pct(value_usd, total_value_usd, 4).unwrap_or(Decimal::ZERO)
        } else {
            Decimal::ZERO
        };

        let cur_active = cur.is_some() && (shares > Decimal::ZERO || value_usd > Decimal::ZERO);
        let prev_active =
            prev.is_some() && (prior_shares > Decimal::ZERO || prior_value_usd > Decimal::ZERO);

        let action = classify_position_action(
            has_prior,
            cur_active,
            prev_active,
            shares,
            prior_shares,
            value_usd,
            prior_value_usd,
        );

        let share_delta_pct = if has_prior && prior_shares > Decimal::ZERO {
            checked_pct(share_delta, prior_shares, 2)
        } else {
            None
        };

        match action {
            FundPositionAction::New => new_count += 1,
            FundPositionAction::Added => added_count += 1,
            FundPositionAction::Unchanged => unchanged_count += 1,
            FundPositionAction::Trimmed => trimmed_count += 1,
            FundPositionAction::Exited => exited_count += 1,
        }

        diffs.push(FundHoldingDiff {
            cusip,
            put_call,
            issuer_name,
            title_of_class,
            ticker,
            exchange,
            asset_id,
            shares,
            prior_shares,
            share_delta,
            share_delta_pct,
            value_usd,
            prior_value_usd,
            value_delta_usd,
            portfolio_weight_pct,
            action,
        });
    }

    // Sort active positions by value descending, with exited positions ordered by prior value descending.
    diffs.sort_by(|a, b| {
        let a_exited = a.action == FundPositionAction::Exited;
        let b_exited = b.action == FundPositionAction::Exited;
        a_exited
            .cmp(&b_exited)
            .then_with(|| b.value_usd.cmp(&a.value_usd))
            .then_with(|| b.prior_value_usd.cmp(&a.prior_value_usd))
            .then_with(|| a.cusip.cmp(&b.cusip))
    });

    FundQuarterSummary {
        period_of_report,
        filing_date,
        prior_period_of_report,
        total_value_usd,
        prior_total_value_usd,
        total_positions: new_count + added_count + unchanged_count + trimmed_count,
        new_count,
        added_count,
        unchanged_count,
        trimmed_count,
        exited_count,
        holdings: diffs,
    }
}

/// Per-fund latest quarter summary used as input to cross-fund rollups.
pub struct FundLatestQuarter<'a> {
    pub fund: &'a TrackedFund,
    pub summary: &'a FundQuarterSummary,
}

/// Compute tracked hedge fund ownership for a single Tome asset (matched by `asset_id`
/// or case-insensitive `ticker`), including `% of shares outstanding` when known.
pub fn compute_ticker_fund_ownership(
    asset_id: AssetId,
    ticker: &str,
    shares_outstanding: Option<Decimal>,
    fund_quarters: &[FundLatestQuarter<'_>],
) -> TickerFundOwnershipSummary {
    let ticker_upper = ticker.trim().to_ascii_uppercase();
    let valid_shares_out = shares_outstanding.filter(|s| *s > Decimal::ZERO);

    let mut rows = Vec::new();
    let mut holders_count = 0_usize;
    let mut added_or_new_count = 0_usize;
    let mut trimmed_or_exited_count = 0_usize;
    let mut total_tracked_shares = Decimal::ZERO;
    let mut total_tracked_value_usd = Decimal::ZERO;

    for fq in fund_quarters {
        if !fq.fund.enabled {
            continue;
        }
        let mut fund_has_active_equity = false;
        let mut fund_added_equity = false;
        let mut fund_trimmed_equity = false;

        for h in &fq.summary.holdings {
            let matches_asset = match h.asset_id {
                Some(aid) => aid == asset_id,
                None => {
                    !ticker_upper.is_empty()
                        && h.ticker
                            .as_deref()
                            .is_some_and(|t| t.trim().eq_ignore_ascii_case(&ticker_upper))
                }
            };
            if !matches_asset {
                continue;
            }

            let pct_of_shares_outstanding = if h.put_call == PutCall::Equity
                && h.shares > Decimal::ZERO
                && let Some(so) = valid_shares_out
            {
                checked_pct(h.shares, so, 2)
            } else {
                None
            };

            if h.put_call == PutCall::Equity {
                if h.action != FundPositionAction::Exited && h.shares > Decimal::ZERO {
                    fund_has_active_equity = true;
                    total_tracked_shares += h.shares;
                    total_tracked_value_usd += h.value_usd;
                }
                match h.action {
                    FundPositionAction::New | FundPositionAction::Added => {
                        fund_added_equity = true;
                    }
                    FundPositionAction::Trimmed | FundPositionAction::Exited => {
                        fund_trimmed_equity = true;
                    }
                    FundPositionAction::Unchanged => {}
                }
            }

            rows.push(TickerFundOwnershipRow {
                fund_id: fq.fund.id,
                fund_name: fq.fund.name.clone(),
                fund_short_name: fq.fund.short_name.clone(),
                fund_category: fq.fund.category,
                period_of_report: fq.summary.period_of_report,
                filing_date: fq.summary.filing_date,
                cusip: h.cusip.clone(),
                put_call: h.put_call,
                shares: h.shares,
                value_usd: h.value_usd,
                portfolio_weight_pct: h.portfolio_weight_pct,
                pct_of_shares_outstanding,
                share_delta: h.share_delta,
                share_delta_pct: h.share_delta_pct,
                action: h.action,
            });
        }

        if fund_has_active_equity {
            holders_count += 1;
        }
        if fund_added_equity {
            added_or_new_count += 1;
        }
        if fund_trimmed_equity {
            trimmed_or_exited_count += 1;
        }
    }

    rows.sort_by(|a, b| {
        let a_exited = a.action == FundPositionAction::Exited;
        let b_exited = b.action == FundPositionAction::Exited;
        a_exited
            .cmp(&b_exited)
            .then_with(|| a.put_call.cmp(&b.put_call))
            .then_with(|| b.value_usd.cmp(&a.value_usd))
            .then_with(|| a.fund_short_name.cmp(&b.fund_short_name))
    });

    let total_pct_of_shares_outstanding = if total_tracked_shares > Decimal::ZERO
        && let Some(so) = valid_shares_out
    {
        checked_pct(total_tracked_shares, so, 2)
    } else {
        None
    };

    TickerFundOwnershipSummary {
        holders_count,
        added_or_new_count,
        trimmed_or_exited_count,
        total_tracked_shares,
        total_tracked_value_usd,
        total_pct_of_shares_outstanding,
        rows,
    }
}

/// Cross-fund Smart Money Consensus rollup across all enabled tracked funds' latest quarters.
/// Groups securities by uppercase ticker when mapped, or by CUSIP when unmapped.
/// Bearish `Put` option legs are excluded from bullish long consensus totals.
pub fn compute_smart_money_consensus(
    fund_quarters: &[FundLatestQuarter<'_>],
    equity_only: bool,
) -> Vec<SmartMoneyConsensusRow> {
    struct FundAcc {
        fund_id: TrackedFundId,
        short_name: String,
        has_prior: bool,
        shares: Decimal,
        prior_shares: Decimal,
        value_usd: Decimal,
        prior_value_usd: Decimal,
        portfolio_weight_pct: Decimal,
    }

    struct Acc {
        cusip: String,
        ticker: Option<String>,
        issuer_name: String,
        asset_id: Option<AssetId>,
        total_shares: Decimal,
        total_value_usd: Decimal,
        net_value_delta_usd: Decimal,
        funds: HashMap<TrackedFundId, FundAcc>,
    }

    let mut groups: HashMap<String, Acc> = HashMap::new();

    for fq in fund_quarters {
        if !fq.fund.enabled {
            continue;
        }
        let has_prior = fq.summary.prior_period_of_report.is_some();
        for h in &fq.summary.holdings {
            if h.put_call == PutCall::Put {
                // Bearish Put options must not inflate bullish long ownership totals.
                continue;
            }
            if equity_only && h.put_call != PutCall::Equity {
                continue;
            }
            let group_key = match &h.ticker {
                Some(t) if !t.trim().is_empty() => format!("T:{}", t.trim().to_ascii_uppercase()),
                _ => format!("C:{}", h.cusip),
            };

            let acc = groups.entry(group_key).or_insert_with(|| Acc {
                cusip: h.cusip.clone(),
                ticker: h.ticker.clone(),
                issuer_name: h.issuer_name.clone(),
                asset_id: h.asset_id,
                total_shares: Decimal::ZERO,
                total_value_usd: Decimal::ZERO,
                net_value_delta_usd: Decimal::ZERO,
                funds: HashMap::new(),
            });

            if acc.asset_id.is_none() {
                acc.asset_id = h.asset_id;
            }
            if acc.ticker.is_none() && h.ticker.is_some() {
                acc.ticker = h.ticker.clone();
            }

            acc.total_shares += h.shares;
            acc.total_value_usd += h.value_usd;
            acc.net_value_delta_usd += h.value_delta_usd;

            acc.funds
                .entry(fq.fund.id)
                .and_modify(|fa| {
                    fa.shares += h.shares;
                    fa.prior_shares += h.prior_shares;
                    fa.value_usd += h.value_usd;
                    fa.prior_value_usd += h.prior_value_usd;
                    fa.portfolio_weight_pct += h.portfolio_weight_pct;
                })
                .or_insert_with(|| FundAcc {
                    fund_id: fq.fund.id,
                    short_name: fq.fund.short_name.clone(),
                    has_prior,
                    shares: h.shares,
                    prior_shares: h.prior_shares,
                    value_usd: h.value_usd,
                    prior_value_usd: h.prior_value_usd,
                    portfolio_weight_pct: h.portfolio_weight_pct,
                });
        }
    }

    let mut rows: Vec<SmartMoneyConsensusRow> = groups
        .into_values()
        .map(|acc| {
            let mut holders_count = 0_usize;
            let mut new_count = 0_usize;
            let mut added_count = 0_usize;
            let mut trimmed_count = 0_usize;
            let mut exited_count = 0_usize;

            let mut funds: Vec<ConsensusFundBrief> = acc
                .funds
                .into_values()
                .map(|fa| {
                    let cur_active = fa.shares > Decimal::ZERO || fa.value_usd > Decimal::ZERO;
                    let prev_active =
                        fa.prior_shares > Decimal::ZERO || fa.prior_value_usd > Decimal::ZERO;
                    let action = classify_position_action(
                        fa.has_prior,
                        cur_active,
                        prev_active,
                        fa.shares,
                        fa.prior_shares,
                        fa.value_usd,
                        fa.prior_value_usd,
                    );
                    let share_delta_pct = if fa.has_prior && fa.prior_shares > Decimal::ZERO {
                        checked_pct(fa.shares - fa.prior_shares, fa.prior_shares, 2)
                    } else {
                        None
                    };
                    if cur_active && action != FundPositionAction::Exited {
                        holders_count += 1;
                    }
                    match action {
                        FundPositionAction::New => new_count += 1,
                        FundPositionAction::Added => added_count += 1,
                        FundPositionAction::Trimmed => trimmed_count += 1,
                        FundPositionAction::Exited => exited_count += 1,
                        FundPositionAction::Unchanged => {}
                    }
                    ConsensusFundBrief {
                        fund_id: fa.fund_id,
                        short_name: fa.short_name,
                        action,
                        value_usd: fa.value_usd,
                        portfolio_weight_pct: fa.portfolio_weight_pct,
                        share_delta_pct,
                    }
                })
                .collect();

            funds.sort_by(|a, b| {
                b.value_usd
                    .cmp(&a.value_usd)
                    .then_with(|| a.short_name.cmp(&b.short_name))
            });

            SmartMoneyConsensusRow {
                cusip: acc.cusip,
                ticker: acc.ticker,
                issuer_name: acc.issuer_name,
                asset_id: acc.asset_id,
                holders_count,
                new_count,
                added_count,
                trimmed_count,
                exited_count,
                total_shares: acc.total_shares,
                total_value_usd: acc.total_value_usd,
                net_value_delta_usd: acc.net_value_delta_usd,
                funds,
            }
        })
        .collect();

    rows.sort_by(|a, b| {
        b.holders_count
            .cmp(&a.holders_count)
            .then_with(|| (b.new_count + b.added_count).cmp(&(a.new_count + a.added_count)))
            .then_with(|| b.total_value_usd.cmp(&a.total_value_usd))
            .then_with(|| a.cusip.cmp(&b.cusip))
    });
    rows
}

/// Bulk map `AssetId -> (active_equity_holders_count, added_or_new_count)` for the Biotech Matrix.
pub fn compute_asset_fund_counts(
    assets: &[(AssetId, String)],
    fund_quarters: &[FundLatestQuarter<'_>],
) -> HashMap<AssetId, (usize, usize)> {
    let mut by_asset_id: HashMap<AssetId, Vec<AssetId>> = HashMap::new();
    let mut by_ticker: HashMap<String, Vec<AssetId>> = HashMap::new();
    for (id, ticker) in assets {
        by_asset_id.entry(*id).or_default().push(*id);
        by_ticker
            .entry(ticker.trim().to_ascii_uppercase())
            .or_default()
            .push(*id);
    }

    let mut counts: HashMap<AssetId, (usize, usize)> = HashMap::new();
    for fq in fund_quarters {
        if !fq.fund.enabled {
            continue;
        }
        let mut fund_held: std::collections::HashSet<AssetId> = std::collections::HashSet::new();
        let mut fund_added: std::collections::HashSet<AssetId> = std::collections::HashSet::new();

        for h in &fq.summary.holdings {
            if h.put_call != PutCall::Equity {
                continue;
            }
            let mut matched_ids: Vec<AssetId> = Vec::new();
            match h.asset_id {
                Some(aid) => {
                    if by_asset_id.contains_key(&aid) {
                        matched_ids.push(aid);
                    }
                }
                None => {
                    if let Some(t) = &h.ticker
                        && !t.trim().is_empty()
                        && let Some(ids) = by_ticker.get(&t.trim().to_ascii_uppercase())
                    {
                        matched_ids.extend(ids.iter().copied());
                    }
                }
            }

            for aid in matched_ids {
                if h.action != FundPositionAction::Exited && h.shares > Decimal::ZERO {
                    fund_held.insert(aid);
                }
                if matches!(
                    h.action,
                    FundPositionAction::New | FundPositionAction::Added
                ) {
                    fund_added.insert(aid);
                }
            }
        }

        for aid in fund_held {
            counts.entry(aid).or_insert((0, 0)).0 += 1;
        }
        for aid in fund_added {
            counts.entry(aid).or_insert((0, 0)).1 += 1;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::domain::funds::FundCategory;
    use crate::ids::FundFilingId;

    fn sample_fund(short: &str, cik: &str) -> TrackedFund {
        TrackedFund {
            id: TrackedFundId::new(),
            cik: cik.into(),
            name: format!("{short} Advisors LP"),
            short_name: short.into(),
            category: FundCategory::BiotechSpecialist,
            enabled: true,
            created_at: Utc::now(),
        }
    }

    fn holding(
        filing_id: FundFilingId,
        cusip: &str,
        put_call: PutCall,
        issuer: &str,
        shares: Decimal,
        value_usd: Decimal,
        asset_id: Option<AssetId>,
    ) -> Fund13fHolding {
        Fund13fHolding {
            filing_id,
            cusip: cusip.into(),
            put_call,
            issuer_name: issuer.into(),
            title_of_class: "COM".into(),
            shares,
            value_usd,
            asset_id,
        }
    }

    #[test]
    fn resolves_restatement_and_new_holdings_amendments() {
        let fund_id = TrackedFundId::new();
        let period = NaiveDate::from_ymd_opt(2025, 12, 31).unwrap();
        let base_id = FundFilingId::new();
        let add_id = FundFilingId::new();
        let restate_id = FundFilingId::new();

        let base = Fund13fFiling {
            id: base_id,
            fund_id,
            accession_number: "0001-26-000001".into(),
            period_of_report: period,
            filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
            is_amendment: false,
            amendment_type: None,
            total_value_usd: dec!(100),
            synced_at: Utc::now(),
        };
        let add_amend = Fund13fFiling {
            id: add_id,
            fund_id,
            accession_number: "0001-26-000002".into(),
            period_of_report: period,
            filing_date: NaiveDate::from_ymd_opt(2026, 2, 20).unwrap(),
            is_amendment: true,
            amendment_type: Some(AmendmentType::NewHoldings),
            total_value_usd: dec!(50),
            synced_at: Utc::now(),
        };
        let restate_amend = Fund13fFiling {
            id: restate_id,
            fund_id,
            accession_number: "0001-26-000003".into(),
            period_of_report: period,
            filing_date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
            is_amendment: true,
            amendment_type: Some(AmendmentType::Restatement),
            total_value_usd: dec!(200),
            synced_at: Utc::now(),
        };

        let h_base = vec![holding(
            base_id,
            "92686J106",
            PutCall::Equity,
            "VIKING",
            dec!(1000),
            dec!(100),
            None,
        )];
        let h_add = vec![holding(
            add_id,
            "60770K107",
            PutCall::Equity,
            "MODERNA",
            dec!(500),
            dec!(50),
            None,
        )];
        let h_restate = vec![holding(
            restate_id,
            "92686J106",
            PutCall::Equity,
            "VIKING",
            dec!(2000),
            dec!(200),
            None,
        )];

        // Base + NewHoldings merges both.
        let (date1, merged) =
            resolve_effective_quarter_holdings(&[(&add_amend, &h_add), (&base, &h_base)]).unwrap();
        assert_eq!(date1, add_amend.filing_date);
        assert_eq!(merged.len(), 2);

        // Subsequent Restatement replaces everything.
        let (date2, restated) = resolve_effective_quarter_holdings(&[
            (&restate_amend, &h_restate),
            (&add_amend, &h_add),
            (&base, &h_base),
        ])
        .unwrap();
        assert_eq!(date2, restate_amend.filing_date);
        assert_eq!(restated.len(), 1);
        assert_eq!(restated[0].shares, dec!(2000));
    }

    #[test]
    fn computes_qoq_diff_ownership_and_consensus() {
        let vktx_id = AssetId::new();
        let f_q3 = FundFilingId::new();
        let f_q4 = FundFilingId::new();
        let f2_q4 = FundFilingId::new();

        let mut cusip_map = HashMap::new();
        cusip_map.insert(
            "92686J106".into(),
            CusipTickerMapping {
                cusip: "92686J106".into(),
                ticker: Some("VKTX".into()),
                exchange: Some("US".into()),
                figi: None,
                name: Some("VIKING THERAPEUTICS".into()),
                source: "openfigi".into(),
                updated_at: Utc::now(),
            },
        );
        let mut ticker_to_asset = HashMap::new();
        ticker_to_asset.insert("VKTX".into(), vktx_id);

        let q3 = vec![
            holding(
                f_q3,
                "92686J106",
                PutCall::Equity,
                "VIKING",
                dec!(1000),
                dec!(50000),
                None,
            ),
            holding(
                f_q3,
                "111111111",
                PutCall::Equity,
                "TRIMMED CO",
                dec!(500),
                dec!(25000),
                None,
            ),
            holding(
                f_q3,
                "222222222",
                PutCall::Equity,
                "EXITED CO",
                dec!(300),
                dec!(15000),
                None,
            ),
            holding(
                f_q3,
                "333333333",
                PutCall::Equity,
                "FLAT CO",
                dec!(100),
                dec!(10000),
                None,
            ),
        ];
        let q4 = vec![
            holding(
                f_q4,
                "92686J106",
                PutCall::Equity,
                "VIKING",
                dec!(1500),
                dec!(90000),
                None,
            ),
            holding(
                f_q4,
                "111111111",
                PutCall::Equity,
                "TRIMMED CO",
                dec!(250),
                dec!(10000),
                None,
            ),
            holding(
                f_q4,
                "333333333",
                PutCall::Equity,
                "FLAT CO",
                dec!(100),
                dec!(10000),
                None,
            ),
            holding(
                f_q4,
                "444444444",
                PutCall::Equity,
                "NEW CO",
                dec!(800),
                dec!(40000),
                None,
            ),
            holding(
                f_q4,
                "92686J106",
                PutCall::Call,
                "VIKING",
                dec!(200),
                dec!(5000),
                None,
            ),
        ];

        let diff1 = compute_fund_quarter_diff(
            NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
            NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
            &q4,
            Some(NaiveDate::from_ymd_opt(2025, 9, 30).unwrap()),
            Some(&q3),
            &cusip_map,
            &ticker_to_asset,
        );

        assert_eq!(diff1.new_count, 2); // NEW CO + VIKING Call
        assert_eq!(diff1.added_count, 1); // VIKING Equity
        assert_eq!(diff1.trimmed_count, 1); // TRIMMED CO
        assert_eq!(diff1.unchanged_count, 1); // FLAT CO
        assert_eq!(diff1.exited_count, 1); // EXITED CO

        let vktx_eq = diff1
            .holdings
            .iter()
            .find(|h| h.cusip == "92686J106" && h.put_call == PutCall::Equity)
            .unwrap();
        assert_eq!(vktx_eq.action, FundPositionAction::Added);
        assert_eq!(vktx_eq.share_delta, dec!(500));
        assert_eq!(vktx_eq.share_delta_pct, Some(dec!(50.00)));
        assert_eq!(vktx_eq.asset_id, Some(vktx_id));

        // Second fund initiates VKTX
        let fund1 = sample_fund("Baker Bros", "0001263508");
        let fund2 = sample_fund("RA Capital", "0001346824");
        let diff2 = compute_fund_quarter_diff(
            NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
            NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
            &[holding(
                f2_q4,
                "92686J106",
                PutCall::Equity,
                "VIKING",
                dec!(500),
                dec!(30000),
                Some(vktx_id),
            )],
            Some(NaiveDate::from_ymd_opt(2025, 9, 30).unwrap()),
            Some(&[]),
            &cusip_map,
            &ticker_to_asset,
        );

        let quarters = vec![
            FundLatestQuarter {
                fund: &fund1,
                summary: &diff1,
            },
            FundLatestQuarter {
                fund: &fund2,
                summary: &diff2,
            },
        ];

        let ownership =
            compute_ticker_fund_ownership(vktx_id, "VKTX", Some(dec!(10000)), &quarters);
        assert_eq!(ownership.holders_count, 2);
        assert_eq!(ownership.added_or_new_count, 2);
        assert_eq!(ownership.total_tracked_shares, dec!(2000));
        assert_eq!(ownership.total_pct_of_shares_outstanding, Some(dec!(20.00)));
        // 3 rows: Baker Bros equity, RA Capital equity, Baker Bros Call
        assert_eq!(ownership.rows.len(), 3);

        let consensus = compute_smart_money_consensus(&quarters, true);
        assert_eq!(consensus[0].ticker.as_deref(), Some("VKTX"));
        assert_eq!(consensus[0].holders_count, 2);
        assert_eq!(consensus[0].new_count, 1);
        assert_eq!(consensus[0].added_count, 1);

        let counts = compute_asset_fund_counts(&[(vktx_id, "VKTX".into())], &quarters);
        assert_eq!(counts.get(&vktx_id), Some(&(2, 2)));
    }

    #[test]
    fn empty_amendment_does_not_wipe_base_and_consensus_handles_cusip_change_and_puts() {
        let fund = sample_fund("Baker Bros", "0001263508");
        let period = NaiveDate::from_ymd_opt(2025, 12, 31).unwrap();
        let base_id = FundFilingId::new();
        let empty_amend_id = FundFilingId::new();

        let base = Fund13fFiling {
            id: base_id,
            fund_id: fund.id,
            accession_number: "0001-26-000001".into(),
            period_of_report: period,
            filing_date: NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
            is_amendment: false,
            amendment_type: None,
            total_value_usd: dec!(100_000),
            synced_at: Utc::now(),
        };
        let empty_amend = Fund13fFiling {
            id: empty_amend_id,
            fund_id: fund.id,
            accession_number: "0001-26-000002".into(),
            period_of_report: period,
            filing_date: NaiveDate::from_ymd_opt(2026, 2, 20).unwrap(),
            is_amendment: true,
            amendment_type: Some(AmendmentType::Restatement),
            total_value_usd: Decimal::ZERO,
            synced_at: Utc::now(),
        };
        let base_rows = vec![holding(
            base_id,
            "92686J106",
            PutCall::Equity,
            "VIKING",
            dec!(1000),
            dec!(100_000),
            None,
        )];
        let (_dt, effective) =
            resolve_effective_quarter_holdings(&[(&base, &base_rows), (&empty_amend, &[])])
                .unwrap();
        assert_eq!(effective.len(), 1);
        assert_eq!(effective[0].shares, dec!(1000));

        // CUSIP change between Q3 (old CUSIP) and Q4 (new CUSIP), both mapped to VKTX,
        // plus a bearish Put on another ticker.
        let mut cusip_map = HashMap::new();
        for c in ["111111111", "222222222"] {
            cusip_map.insert(
                c.into(),
                CusipTickerMapping {
                    cusip: c.into(),
                    ticker: Some("VKTX".into()),
                    exchange: Some("US".into()),
                    figi: None,
                    name: Some("VIKING".into()),
                    source: "manual".into(),
                    updated_at: Utc::now(),
                },
            );
        }
        cusip_map.insert(
            "333333333".into(),
            CusipTickerMapping {
                cusip: "333333333".into(),
                ticker: Some("PUTONLY".into()),
                exchange: Some("US".into()),
                figi: None,
                name: Some("PUT ONLY CO".into()),
                source: "manual".into(),
                updated_at: Utc::now(),
            },
        );
        // Cleared CUSIP override must clear stale stored asset_id.
        let stale_asset_id = AssetId::new();
        cusip_map.insert(
            "444444444".into(),
            CusipTickerMapping {
                cusip: "444444444".into(),
                ticker: None,
                exchange: None,
                figi: None,
                name: None,
                source: "manual".into(),
                updated_at: Utc::now(),
            },
        );

        let q3 = vec![holding(
            base_id,
            "111111111",
            PutCall::Equity,
            "VIKING OLD",
            dec!(1000),
            dec!(50_000),
            None,
        )];
        let q4 = vec![
            holding(
                base_id,
                "222222222",
                PutCall::Equity,
                "VIKING NEW",
                dec!(1500),
                dec!(90_000),
                None,
            ),
            holding(
                base_id,
                "333333333",
                PutCall::Put,
                "PUT ONLY CO",
                dec!(500),
                dec!(20_000),
                None,
            ),
            holding(
                base_id,
                "444444444",
                PutCall::Equity,
                "CLEARED CO",
                dec!(100),
                dec!(5_000),
                Some(stale_asset_id),
            ),
        ];

        let summary = compute_fund_quarter_diff(
            period,
            base.filing_date,
            &q4,
            Some(NaiveDate::from_ymd_opt(2025, 9, 30).unwrap()),
            Some(&q3),
            &cusip_map,
            &HashMap::new(),
        );
        let cleared_row = summary
            .holdings
            .iter()
            .find(|h| h.cusip == "444444444")
            .unwrap();
        assert_eq!(cleared_row.asset_id, None);

        let consensus = compute_smart_money_consensus(
            &[FundLatestQuarter {
                fund: &fund,
                summary: &summary,
            }],
            false,
        );
        // Bearish Put must not appear in long Smart Money Consensus.
        assert!(
            consensus
                .iter()
                .all(|r| r.ticker.as_deref() != Some("PUTONLY"))
        );
        // Merged VKTX position across CUSIP change is active & Added (+50%), not Exited.
        let vktx = consensus
            .iter()
            .find(|r| r.ticker.as_deref() == Some("VKTX"))
            .unwrap();
        assert_eq!(vktx.holders_count, 1);
        assert_eq!(vktx.added_count, 1);
        assert_eq!(vktx.exited_count, 0);
        assert_eq!(vktx.funds[0].action, FundPositionAction::Added);
        assert_eq!(vktx.funds[0].share_delta_pct, Some(dec!(50.00)));
    }

    #[test]
    fn multi_exchange_asset_matching_is_consistent_across_ownership_and_matrix() {
        let us_id = AssetId::new();
        let eu_id = AssetId::new();
        let fund = sample_fund("Baker Bros", "0001263508");
        let f_id = FundFilingId::new();

        let mut cusip_map = HashMap::new();
        cusip_map.insert(
            "92686J106".into(),
            CusipTickerMapping {
                cusip: "92686J106".into(),
                ticker: Some("VKTX".into()),
                exchange: Some("NASDAQ".into()),
                figi: None,
                name: None,
                source: "manual".into(),
                updated_at: Utc::now(),
            },
        );
        let mut t2a = HashMap::new();
        t2a.insert("VKTX".into(), us_id);

        let summary = compute_fund_quarter_diff(
            NaiveDate::from_ymd_opt(2025, 12, 31).unwrap(),
            NaiveDate::from_ymd_opt(2026, 2, 14).unwrap(),
            &[holding(
                f_id,
                "92686J106",
                PutCall::Equity,
                "VIKING",
                dec!(1000),
                dec!(50_000),
                Some(us_id),
            )],
            None,
            None,
            &cusip_map,
            &t2a,
        );
        let fq = [FundLatestQuarter {
            fund: &fund,
            summary: &summary,
        }];

        let us_own = compute_ticker_fund_ownership(us_id, "VKTX", None, &fq);
        let eu_own = compute_ticker_fund_ownership(eu_id, "VKTX", None, &fq);
        let counts =
            compute_asset_fund_counts(&[(us_id, "VKTX".into()), (eu_id, "VKTX".into())], &fq);
        assert_eq!(us_own.holders_count, 1);
        assert_eq!(eu_own.holders_count, 0);
        assert_eq!(counts.get(&us_id), Some(&(1, 0)));
        assert_eq!(counts.get(&eu_id), None);
    }
}
