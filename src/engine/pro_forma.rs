//! Pure, deterministic post-quarter financing, debt-facility draw, and
//! pre-funded warrant / fully-diluted share-count extraction and pro-forma
//! runway / market-cap adjustment engine (zero I/O, exact `Decimal`).

use std::collections::HashMap;
use std::str::FromStr;

use chrono::{Duration, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::research::{
    BiotechFinancials, CachedSecFilingDocument, FinancingEventKind, FinancingEventSignal,
    RunwayStatus, RunwaySummary, RunwayTier, ShareStructureSignal,
};
use crate::engine::math::clip_chars;
use crate::engine::research::compute_runway;

const MONTHS_PER_QUARTER: Decimal = dec!(3);
const AVG_DAYS_PER_MONTH: Decimal = dec!(30.4375);
const CRITICAL_RUNWAY_MONTHS: Decimal = dec!(12);
const WATCH_RUNWAY_MONTHS: Decimal = dec!(18);
const MAX_PROJECTED_MONTHS: Decimal = dec!(600);

const MIN_FINANCING_AMOUNT_USD: Decimal = dec!(1_000_000);
const MAX_FINANCING_AMOUNT_USD: Decimal = dec!(50_000_000_000);
const MIN_WARRANT_SHARES: Decimal = dec!(10_000);
const MAX_WARRANT_SHARES: Decimal = dec!(50_000_000_000);
const DEDUP_WINDOW_DAYS: i64 = 21;
const MAX_POST_QUARTER_LOOKAHEAD_DAYS: i64 = 550;

/// Lightweight borrowed view over a cached SEC filing document for pure extraction.
#[derive(Debug, Clone, Copy)]
pub struct FilingTextContext<'a> {
    pub plain_text: &'a str,
    pub filing_date: Option<NaiveDate>,
    pub form_type: Option<&'a str>,
    pub accession_number: Option<&'a str>,
    pub doc_role: &'a str,
}

impl<'a> FilingTextContext<'a> {
    pub fn from_cached(doc: &'a CachedSecFilingDocument) -> Self {
        Self {
            plain_text: &doc.document.plain_text,
            filing_date: doc.filing_date,
            form_type: doc
                .form_type
                .as_deref()
                .or(Some(doc.document.doc_type.as_str())),
            accession_number: Some(doc.document.accession_number.as_str()),
            doc_role: &doc.document.doc_role,
        }
    }
}

/// Aggregated pro-forma adjustments derived from cached SEC filings for one asset.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProFormaAdjustments {
    pub post_quarter_financings: Vec<FinancingEventSignal>,
    pub cash_delta: Decimal,
    pub debt_delta: Decimal,
    pub latest_financing_date: Option<NaiveDate>,
    pub share_structure: Option<ShareStructureSignal>,
    pub effective_fully_diluted_shares: Option<Decimal>,
}

/// Extracts financing events (public offerings, greenshoes, PIPEs, ATM proceeds,
/// non-dilutive debt draws) and pre-funded warrant / share-structure signals from
/// a single filing's plain text.
pub fn extract_financing_signals(
    ctx: &FilingTextContext<'_>,
) -> (Vec<FinancingEventSignal>, Option<ShareStructureSignal>) {
    if is_ownership_only_form(ctx.form_type) {
        return (Vec::new(), None);
    }

    let mut events = Vec::new();
    let mut best_share: Option<ShareStructureSignal> = None;

    for segment in iter_clean_segments(ctx.plain_text) {
        if let Some(ev) = parse_financing_event_segment(segment, ctx) {
            push_dedup_within_doc(&mut events, ev);
        }
        if let Some(sh) = parse_share_structure_segment(segment, ctx) {
            merge_share_structure(&mut best_share, sh);
        }
    }

    (events, best_share)
}

/// Aggregates deduplicated post-quarter financing events and the latest
/// pre-funded warrant / fully-diluted share count across an asset's cached filings.
pub fn compute_pro_forma_adjustments(
    fin: &BiotechFinancials,
    docs: &[FilingTextContext<'_>],
) -> ProFormaAdjustments {
    if docs.is_empty() {
        return ProFormaAdjustments::default();
    }

    let newest_filing_date = docs.iter().filter_map(|d| d.filing_date).max();

    // Group per-accession events so `primary` + `ex99_1` of the same filing don't double-count.
    let mut by_accession: HashMap<String, Vec<FinancingEventSignal>> = HashMap::new();
    let mut unkeyed_events: Vec<FinancingEventSignal> = Vec::new();
    let mut share_candidates: Vec<(Option<NaiveDate>, u8, ShareStructureSignal)> = Vec::new();

    for ctx in docs {
        if is_ownership_only_form(ctx.form_type) {
            continue;
        }
        let (doc_events, doc_share) = extract_financing_signals(ctx);

        if let Some(sh) = doc_share {
            let role_priority = match ctx.doc_role {
                "business_summary" => 3,
                "ex99_1" => 2,
                "primary" => 1,
                _ => 0,
            };
            share_candidates.push((ctx.filing_date, role_priority, sh));
        }

        let is_post_quarter = match (fin.period_end_date, ctx.filing_date) {
            (Some(ped), Some(fdate)) => {
                fdate > ped && (fdate - ped).num_days() <= MAX_POST_QUARTER_LOOKAHEAD_DAYS
            }
            (None, Some(fdate)) => newest_filing_date
                .map(|latest| (latest - fdate).num_days() <= 365)
                .unwrap_or(true),
            (None, None) => true,
            (Some(_), None) => false,
        };

        if !is_post_quarter {
            continue;
        }

        for ev in doc_events {
            if let Some(acc) = ev.accession_number.clone() {
                let list = by_accession.entry(acc).or_default();
                push_dedup_within_doc(list, ev);
            } else {
                unkeyed_events.push(ev);
            }
        }
    }

    let mut all_events: Vec<FinancingEventSignal> = by_accession
        .into_values()
        .flatten()
        .chain(unkeyed_events)
        .collect();

    // Sort chronologically (oldest first) so closing/greenshoe-inclusive filings cleanly
    // supersede earlier pricing-only filings within the 21-day dedup window.
    all_events.sort_by(|a, b| {
        a.filing_date
            .cmp(&b.filing_date)
            .then_with(|| a.accession_number.cmp(&b.accession_number))
            .then_with(|| a.amount.cmp(&b.amount))
    });

    let deduped = deduplicate_across_filings(all_events);

    let mut cash_delta = Decimal::ZERO;
    let mut debt_delta = Decimal::ZERO;
    let mut latest_financing_date: Option<NaiveDate> = None;

    for ev in &deduped {
        if let Some(sum) = cash_delta.checked_add(ev.amount) {
            cash_delta = sum;
        }
        if ev.adds_debt
            && let Some(sum) = debt_delta.checked_add(ev.amount)
        {
            debt_delta = sum;
        }
        if let Some(fd) = ev.filing_date {
            latest_financing_date = Some(match latest_financing_date {
                Some(prev) => prev.max(fd),
                None => fd,
            });
        }
    }

    // Pick newest filing with pre-funded warrant / share-structure disclosure.
    share_candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut share_structure = share_candidates.into_iter().next().map(|(_, _, sh)| sh);

    // Guard against double-counting stale PFWs from an older filing that were
    // already exercised into `fin.shares_outstanding` by a later `period_end_date`.
    if let (Some(sh), Some(ped), Some(xbrl_shares)) = (
        share_structure.as_ref(),
        fin.period_end_date,
        fin.shares_outstanding,
    ) && let (Some(sh_date), Some(pfw), Some(rep_common)) = (
        sh.filing_date,
        sh.pre_funded_warrant_shares,
        sh.reported_common_shares,
    ) && sh_date < ped
        && pfw > Decimal::ZERO
        && rep_common > Decimal::ZERO
    {
        let prior_combined = rep_common.checked_add(pfw).unwrap_or(rep_common);
        if xbrl_shares >= rep_common + pfw * dec!(0.85) || xbrl_shares >= prior_combined {
            share_structure = None;
        }
    }

    let effective_fully_diluted_shares = share_structure.as_ref().and_then(|sh| {
        let pfw = sh.pre_funded_warrant_shares.unwrap_or(Decimal::ZERO);
        let common_base = match (fin.shares_outstanding, sh.reported_common_shares) {
            (Some(xbrl), Some(rep)) => Some(xbrl.max(rep)),
            (Some(xbrl), None) => Some(xbrl),
            (None, Some(rep)) => Some(rep),
            (None, None) => None,
        };
        let computed = if pfw > Decimal::ZERO {
            common_base.and_then(|c| c.checked_add(pfw))
        } else {
            None
        };
        match (sh.fully_diluted_shares, computed) {
            (Some(explicit), Some(calc)) => Some(explicit.max(calc)),
            (Some(explicit), None) => Some(explicit),
            (None, Some(calc)) => Some(calc),
            (None, None) => None,
        }
    });

    ProFormaAdjustments {
        post_quarter_financings: deduped,
        cash_delta,
        debt_delta,
        latest_financing_date,
        share_structure,
        effective_fully_diluted_shares,
    }
}

/// Computes `RunwaySummary` enriched with auto-detected post-quarter financing
/// proceeds, non-dilutive debt draws, and pre-funded warrant / fully-diluted share
/// counts. Manual `override_cash` / `override_debt` always take precedence.
pub fn compute_runway_with_pro_forma(
    fin: &BiotechFinancials,
    docs: &[FilingTextContext<'_>],
    today: NaiveDate,
) -> RunwaySummary {
    let mut summary = compute_runway(fin, today);
    let pf = compute_pro_forma_adjustments(fin, docs);

    // Always surface share structure (PFWs / FD shares) and detected post-quarter events.
    if let Some(ref sh) = pf.share_structure {
        summary.pre_funded_warrant_shares = sh.pre_funded_warrant_shares;
        summary.fully_diluted_shares = pf.effective_fully_diluted_shares;
        if !sh.evidence.is_empty() {
            summary.share_structure_note = Some(sh.evidence.clone());
        }
    }
    summary.post_quarter_financings = pf.post_quarter_financings;
    if pf.cash_delta > Decimal::ZERO {
        summary.pro_forma_cash_delta = Some(pf.cash_delta);
    }
    if pf.debt_delta > Decimal::ZERO {
        summary.pro_forma_debt_delta = Some(pf.debt_delta);
    }

    let is_usd_reporting = fin.reporting_currency.trim().is_empty()
        || fin.reporting_currency.trim().eq_ignore_ascii_case("USD");
    let apply_cash =
        is_usd_reporting && fin.override_cash.is_none() && pf.cash_delta > Decimal::ZERO;
    let apply_debt =
        is_usd_reporting && fin.override_debt.is_none() && pf.debt_delta > Decimal::ZERO;

    if !apply_cash && !apply_debt {
        return summary;
    }

    if apply_cash {
        let base_cash = summary.total_cash;
        summary.reported_cash = base_cash;
        let new_cash = match base_cash {
            Some(c) => c.checked_add(pf.cash_delta),
            None => Some(pf.cash_delta),
        };
        summary.total_cash = new_cash;
        summary.cash_is_pro_forma = true;
        if base_cash.is_none() && summary.anchor_date.is_none() {
            summary.anchor_date = pf.latest_financing_date;
        }
    }

    if apply_debt {
        let base_debt = summary.total_debt.unwrap_or(Decimal::ZERO);
        summary.total_debt = base_debt.checked_add(pf.debt_delta);
        summary.debt_is_pro_forma = true;
    }

    summary.net_cash = summary
        .total_cash
        .and_then(|c| c.checked_sub(summary.total_debt.unwrap_or(Decimal::ZERO)));

    // Recompute runway months, tier, and cash-out date from updated pro-forma cash.
    if apply_cash
        && summary.status == RunwayStatus::Burning
        && let (Some(cash), Some(burn)) = (summary.total_cash, summary.effective_quarterly_burn)
        && burn > Decimal::ZERO
    {
        let effective_anchor = summary.anchor_date.unwrap_or(today);
        let elapsed_days = (today - effective_anchor).num_days().max(0);
        let raw_elapsed_months = Decimal::from(elapsed_days)
            .checked_div(AVG_DAYS_PER_MONTH)
            .unwrap_or(Decimal::ZERO);
        summary.elapsed_months = if elapsed_days > 0 {
            let mut em = raw_elapsed_months.round_dp(1);
            em.rescale(1);
            Some(em)
        } else {
            None
        };

        let raw_reported_opt = if cash <= Decimal::ZERO {
            Some(Decimal::ZERO)
        } else {
            cash.checked_mul(MONTHS_PER_QUARTER)
                .and_then(|num| num.checked_div(burn))
        };

        if let Some(raw_reported) = raw_reported_opt {
            let mut reported = raw_reported.round_dp(1);
            reported.rescale(1);

            let raw_remaining = raw_reported
                .checked_sub(raw_elapsed_months)
                .unwrap_or(Decimal::ZERO)
                .max(Decimal::ZERO);
            let mut remaining = raw_remaining.round_dp(1);
            remaining.rescale(1);

            summary.tier = if remaining < CRITICAL_RUNWAY_MONTHS {
                RunwayTier::Critical
            } else if remaining < WATCH_RUNWAY_MONTHS {
                RunwayTier::Watch
            } else {
                RunwayTier::Healthy
            };

            summary.cash_out_date = if reported <= MAX_PROJECTED_MONTHS {
                reported
                    .checked_mul(AVG_DAYS_PER_MONTH)
                    .and_then(|d| d.round().to_i64())
                    .and_then(|days| effective_anchor.checked_add_signed(Duration::days(days)))
            } else {
                None
            };
            summary.runway_months = Some(remaining);
            summary.reported_runway_months = Some(reported);
        }
    }

    summary
}

/// Resolves effective Market Cap (in asset currency), adjusting upward when
/// pre-funded warrants / fully diluted shares meaningfully (>5%) exceed the
/// basic share count implied by reported Market Cap (e.g., YARW 23.7M PFWs vs
/// 11.5M common shares).
///
/// Returns `(effective_market_cap, is_pro_forma_adjusted)`.
pub fn resolve_pro_forma_market_cap(
    reported_market_cap: Option<Decimal>,
    spot_price: Option<Decimal>,
    runway: Option<&RunwaySummary>,
) -> (Option<Decimal>, bool) {
    let Some(r) = runway else {
        return (reported_market_cap, false);
    };
    let Some(fd_shares) = r.fully_diluted_shares else {
        return (reported_market_cap, false);
    };
    if fd_shares <= Decimal::ZERO {
        return (reported_market_cap, false);
    }

    // Only apply dilution adjustment when pre-funded warrants are actually present
    // or fully-diluted shares exceed XBRL basic shares by >5%.
    let has_pfw = r
        .pre_funded_warrant_shares
        .is_some_and(|pfw| pfw > Decimal::ZERO);
    let exceeds_basic = r
        .shares_outstanding
        .is_some_and(|basic| basic > Decimal::ZERO && fd_shares > basic * dec!(1.05));
    if !has_pfw && !exceeds_basic {
        return (reported_market_cap, false);
    }

    if let Some(price) = spot_price
        && price > Decimal::ZERO
        && let Some(pf_mcap) = price.checked_mul(fd_shares).map(|v| v.round_dp(2))
    {
        if let Some(rep) = reported_market_cap
            && rep > Decimal::ZERO
            && let Some(implied_shares) = rep.checked_div(price)
        {
            // Avoid double-counting if Yahoo's market cap already includes PFWs.
            if fd_shares <= implied_shares * dec!(1.05) {
                return (reported_market_cap, false);
            }
        }
        return (Some(pf_mcap), true);
    }

    if let (Some(rep), Some(basic)) = (reported_market_cap, r.shares_outstanding)
        && rep > Decimal::ZERO
        && basic > Decimal::ZERO
        && fd_shares > basic * dec!(1.05)
        && let Some(scaled) = rep
            .checked_mul(fd_shares)
            .and_then(|num| num.checked_div(basic))
            .map(|v| v.round_dp(2))
    {
        return (Some(scaled), true);
    }

    (reported_market_cap, false)
}

// ---------------------------------------------------------------------------
// Internal deterministic parsers (zero external regex dependencies)
// ---------------------------------------------------------------------------

fn is_ownership_only_form(form_type: Option<&str>) -> bool {
    let Some(ft) = form_type else {
        return false;
    };
    let up = ft.trim().to_ascii_uppercase();
    up.starts_with("SC 13")
        || up.starts_with("SCHEDULE 13")
        || up == "3"
        || up == "4"
        || up == "5"
        || up == "3/A"
        || up == "4/A"
        || up == "5/A"
        || up.starts_with("13F")
}

fn iter_clean_segments(plain_text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for raw_line in plain_text.lines() {
        let line = raw_line.trim();
        if line.len() < 16 {
            continue;
        }
        if line.len() <= 280 {
            out.push(line);
            continue;
        }
        // Split long paragraphs on sentence boundaries `. <Upper>` so multi-sentence
        // financing paragraphs keep each clause scoped cleanly.
        let bytes = line.as_bytes();
        let mut start = 0usize;
        let mut i = 0usize;
        while i + 2 < bytes.len() {
            if bytes[i] == b'.' && bytes[i + 1] == b' ' && bytes[i + 2].is_ascii_uppercase() {
                let prev_word_is_abbrev = ends_with_common_abbrev(&line[start..=i]);
                if !prev_word_is_abbrev && i + 1 - start >= 24 {
                    let seg = line[start..=i].trim();
                    if seg.len() >= 16 {
                        out.push(seg);
                    }
                    start = i + 2;
                    i += 2;
                    continue;
                }
            }
            i += 1;
        }
        let tail = line[start..].trim();
        if tail.len() >= 16 {
            out.push(tail);
        }
    }
    out
}

fn ends_with_common_abbrev(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.ends_with("inc.")
        || lower.ends_with("corp.")
        || lower.ends_with("ltd.")
        || lower.ends_with("u.s.")
        || lower.ends_with("no.")
        || lower.ends_with("sec.")
        || lower.ends_with("approx.")
        || lower.ends_with("co.")
        || lower.ends_with("dr.")
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

#[derive(Debug, Clone, Copy)]
struct DollarMatch {
    start: usize,
    end: usize,
    amount: Decimal,
}

fn extract_dollar_amounts(text: &str) -> Vec<DollarMatch> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < len {
        if bytes[i] != b'$' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let num_start = i;
        let mut has_digit = false;
        let mut dot_seen = false;
        while i < len {
            let b = bytes[i];
            if b.is_ascii_digit() {
                has_digit = true;
                i += 1;
            } else if b == b',' && has_digit {
                i += 1;
            } else if b == b'.' && !dot_seen {
                // Only consume decimal point if followed by a digit.
                if i + 1 < len && bytes[i + 1].is_ascii_digit() {
                    dot_seen = true;
                    i += 1;
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        if !has_digit {
            continue;
        }

        let num_str = text[num_start..i].replace(',', "");
        let Ok(base) = Decimal::from_str(&num_str) else {
            continue;
        };

        // Check optional unit word (`million`, `billion`, `thousand`, `M`, `B`, `MM`).
        let mut j = i;
        while j < len && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let unit_start = j;
        while j < len && bytes[j].is_ascii_alphabetic() {
            j += 1;
        }
        let unit_word = text[unit_start..j].to_ascii_lowercase();
        let (scale, end) = match unit_word.as_str() {
            "billion" | "billions" | "bn" | "b" => (dec!(1_000_000_000), j),
            "million" | "millions" | "mm" | "m" => (dec!(1_000_000), j),
            "thousand" | "thousands" | "k" => (dec!(1_000), j),
            _ => (Decimal::ONE, i),
        };

        // Skip per-share / per-warrant / exercise price figures.
        let after_end = ceil_char_boundary(text, end.saturating_add(28).min(len));
        let after_slice = text[end..after_end].to_ascii_lowercase();
        if after_slice.starts_with(" per share")
            || after_slice.starts_with("/share")
            || after_slice.starts_with(" per warrant")
            || after_slice.starts_with(" per pre-funded")
            || after_slice.starts_with(" per unit")
            || after_slice.starts_with(" per ads")
        {
            continue;
        }

        let Some(amount) = base.checked_mul(scale).map(|d| d.normalize()) else {
            continue;
        };
        if (MIN_FINANCING_AMOUNT_USD..=MAX_FINANCING_AMOUNT_USD).contains(&amount) {
            out.push(DollarMatch { start, end, amount });
        }
    }

    out
}

fn parse_financing_event_segment(
    segment: &str,
    ctx: &FilingTextContext<'_>,
) -> Option<FinancingEventSignal> {
    let lower = segment.to_ascii_lowercase();

    // Quick reject for clearly non-financing topics.
    if contains_any(
        &lower,
        &[
            "share repurchase",
            "stock repurchase",
            "buyback program",
            "eligible to receive",
            "potential milestone",
            "future milestone",
            "milestone payment",
            "milestone payments",
            "royalty",
            "royalties",
            "market capitalization",
            "research and development expenses",
            "general and administrative expenses",
            "net loss was",
            "net loss of",
        ],
    ) {
        return None;
    }

    // Reject earnings-release recaps of prior in-quarter financings already
    // reflected in quarter-end XBRL cash/debt (unless explicitly post-quarter).
    let is_prior_quarter_recap = contains_any(
        &lower,
        &[
            "during the first quarter",
            "during the second quarter",
            "during the third quarter",
            "during the fourth quarter",
            "in the first quarter",
            "in the second quarter",
            "in the third quarter",
            "in the fourth quarter",
            "during the three months ended",
            "during the six months ended",
            "during the nine months ended",
            "for the three months ended",
            "for the nine months ended",
            "for the quarter ended",
            "during q1 ",
            "during q2 ",
            "during q3 ",
            "during q4 ",
        ],
    ) && !contains_any(
        &lower,
        &[
            "subsequent to",
            "after quarter end",
            "after the quarter",
            "following the quarter",
            "post-quarter",
        ],
    );
    if is_prior_quarter_recap {
        return None;
    }

    let amounts = extract_dollar_amounts(segment);
    if amounts.is_empty() {
        return None;
    }

    // 1. Non-dilutive debt facility draw (e.g., AVIR $65M Hercules Capital draw).
    const DEBT_FACILITY_CUES: &[&str] = &[
        "term loan",
        "loan and security agreement",
        "credit facility",
        "credit agreement",
        "debt facility",
        "venture debt",
        "senior secured loan",
        "hercules",
        "oxford finance",
        "pharmakon",
        "k2 healthventures",
        "slr investment",
        "horizon technology",
        "avenue venture",
        "silicon valley bank",
    ];
    const DEBT_DRAW_CUES: &[&str] = &[
        "funded at closing",
        "funded upon closing",
        "initial tranche",
        "tranche 1",
        "tranche a",
        "tranche b",
        "tranche 2",
        "tranche 3",
        "drew ",
        "drawn",
        "drawdown",
        "draw down",
        "borrowed",
        "initial funding",
        "initial draw",
        "closing draw",
        "funded an initial",
        "funded $",
        "funded approximately",
    ];

    if contains_any(&lower, DEBT_FACILITY_CUES)
        && contains_any(&lower, DEBT_DRAW_CUES)
        && let Some(drawn) = pick_debt_draw_amount(&lower, &amounts)
    {
        let lender = detect_lender_label(&lower).unwrap_or("Term Loan Facility");
        return Some(FinancingEventSignal {
            kind: FinancingEventKind::DebtFacilityDraw,
            amount: drawn.amount,
            is_net_proceeds: false,
            adds_debt: true,
            filing_date: ctx.filing_date,
            form_type: ctx.form_type.map(str::to_string),
            accession_number: ctx.accession_number.map(str::to_string),
            label: format!("{lender} Draw"),
            evidence: clip_chars(segment, 220),
        });
    }

    // Reject unexercised shelf / ATM capacity registrations (not actual cash raised).
    let is_shelf_capacity = contains_any(
        &lower,
        &[
            "shelf registration",
            "universal shelf",
            "from time to time",
            "may offer and sell",
            "aggregate offering price of up to",
            "registering the resale",
            "resale of up to",
            "for the sale of up to",
        ],
    );
    let has_completed_sale_cue = contains_any(
        &lower,
        &[
            "received gross proceeds",
            "received net proceeds",
            "resulting in gross proceeds",
            "resulting in net proceeds",
            "resulting in additional gross proceeds",
            "resulting in additional net proceeds",
            "aggregate gross proceeds of",
            "aggregate net proceeds of",
            "gross proceeds of",
            "net proceeds of",
            "sold an aggregate",
            "issued and sold",
        ],
    );
    if is_shelf_capacity && !has_completed_sale_cue {
        return None;
    }

    // 2. Greenshoe / underwriter over-allotment option exercise (e.g., ADRX $62.3M greenshoe).
    const GREENSHOE_CUES: &[&str] = &[
        "greenshoe",
        "overallotment",
        "over-allotment",
        "option to purchase additional",
        "underwriters' option",
        "underwriters’ option",
        "underwriter's option",
        "exercised in full their option",
        "exercised their option to purchase",
        "full exercise of the underwriters",
        "partial exercise of the underwriters",
    ];
    const GREENSHOE_EXERCISED_CUES: &[&str] = &[
        "exercised",
        "exercise of",
        "additional gross proceeds",
        "additional net proceeds",
        "greenshoe",
    ];

    let mentions_greenshoe = contains_any(&lower, GREENSHOE_CUES);
    let mentions_granted_option_only = contains_any(
        &lower,
        &[
            "granted the underwriters a 30-day option",
            "granted the underwriters an option",
            "has granted the underwriters",
            "30-day option to purchase",
        ],
    ) && !contains_any(&lower, &["exercised", "exercise of"]);

    if mentions_greenshoe
        && !mentions_granted_option_only
        && contains_any(&lower, GREENSHOE_EXERCISED_CUES)
    {
        let has_proceeds_cue = contains_any(
            &lower,
            &[
                "proceeds",
                "raising",
                "raised",
                "received",
                "aggregate purchase price",
            ],
        );
        if has_proceeds_cue {
            let includes_base_offering =
                contains_any(
                    &lower,
                    &[
                        "including the full exercise",
                        "including full exercise",
                        "including the exercise",
                        "including partial exercise",
                        "inclusive of the",
                        "total gross proceeds",
                        "total net proceeds",
                    ],
                ) && contains_any(&lower, &["public offering", "underwritten", "ipo"]);

            let (picked, is_net) = pick_proceeds_amount(&lower, &amounts)?;
            let (kind, label) = if includes_base_offering {
                (
                    FinancingEventKind::PublicOffering,
                    "Public Offering (incl. greenshoe)".to_string(),
                )
            } else {
                (
                    FinancingEventKind::GreenshoeExercise,
                    "Greenshoe / Over-allotment".to_string(),
                )
            };
            return Some(FinancingEventSignal {
                kind,
                amount: picked.amount,
                is_net_proceeds: is_net,
                adds_debt: false,
                filing_date: ctx.filing_date,
                form_type: ctx.form_type.map(str::to_string),
                accession_number: ctx.accession_number.map(str::to_string),
                label,
                evidence: clip_chars(segment, 220),
            });
        }
    }

    // 3. Equity offerings (public offering, registered direct, PIPE / private placement, ATM sales).
    const PUBLIC_OFFERING_CUES: &[&str] = &[
        "public offering",
        "underwritten offering",
        "registered direct",
        "follow-on offering",
        "initial public offering",
    ];
    const PIPE_CUES: &[&str] = &[
        "private placement",
        "pipe financing",
        "pipe offering",
        "securities purchase agreement",
        "private investment in public equity",
        "concurrent private placement",
    ];
    const ATM_CUES: &[&str] = &[
        "at-the-market",
        "atm offering",
        "atm facility",
        "atm program",
        "sales agreement",
    ];
    const PROCEEDS_CUES: &[&str] = &[
        "gross proceeds",
        "net proceeds",
        "aggregate proceeds",
        "total proceeds",
        "proceeds of approximately",
        "proceeds of $",
        "raising approximately",
        "raised approximately",
        "raised $",
        "aggregate purchase price of",
    ];

    if !contains_any(&lower, PROCEEDS_CUES) {
        return None;
    }

    let (kind, label) = if contains_any(&lower, PUBLIC_OFFERING_CUES) {
        (FinancingEventKind::PublicOffering, "Public Offering")
    } else if contains_any(&lower, PIPE_CUES) {
        (
            FinancingEventKind::PrivatePlacement,
            "Private Placement / PIPE",
        )
    } else if contains_any(&lower, ATM_CUES) && has_completed_sale_cue {
        (FinancingEventKind::AtmProceeds, "ATM Equity Sales")
    } else {
        return None;
    };

    let (picked, is_net) = pick_proceeds_amount(&lower, &amounts)?;
    Some(FinancingEventSignal {
        kind,
        amount: picked.amount,
        is_net_proceeds: is_net,
        adds_debt: false,
        filing_date: ctx.filing_date,
        form_type: ctx.form_type.map(str::to_string),
        accession_number: ctx.accession_number.map(str::to_string),
        label: label.to_string(),
        evidence: clip_chars(segment, 220),
    })
}

fn pick_debt_draw_amount(lower: &str, amounts: &[DollarMatch]) -> Option<DollarMatch> {
    let mut best: Option<(i32, DollarMatch)> = None;

    for (idx, &m) in amounts.iter().enumerate() {
        let prev_end = if idx > 0 { amounts[idx - 1].end } else { 0 };
        let next_start = if idx + 1 < amounts.len() {
            amounts[idx + 1].start
        } else {
            lower.len()
        };
        let win_start = floor_char_boundary(lower, m.start.saturating_sub(55).max(prev_end));
        let win_end = ceil_char_boundary(lower, (m.end + 55).min(next_start));
        let before = &lower[win_start..m.start];
        let after = &lower[m.end..win_end];
        let local = &lower[win_start..win_end];

        let mut score = 0i32;

        if contains_any(
            after,
            &[
                "funded at closing",
                "funded upon closing",
                "was funded",
                "funded initially",
                "drawn at closing",
                "drawn upon closing",
                "was drawn",
                "borrowed at closing",
            ],
        ) || contains_any(
            before,
            &[
                "initial tranche of",
                "tranche 1 of",
                "tranche a of",
                "tranche b of",
                "initial funding of",
                "initial draw of",
                "funded an initial",
                "funded ",
                "drew ",
                "drawn ",
                "drawdown of",
                "draw down of",
                "borrowed ",
                "received ",
            ],
        ) {
            score += 10;
        }

        if contains_any(
            before,
            &[
                "up to ",
                "aggregate principal amount of up to",
                "facility of up to",
                "facility of ",
                "total commitment of",
                "additional ",
                "remaining ",
            ],
        ) || contains_any(
            after,
            &[
                "term loan facility",
                "credit facility",
                "loan facility",
                "debt facility",
                "available upon",
                "subject to",
            ],
        ) {
            score -= 8;
        }

        // Reject if local context clearly describes an undrawn/conditional tranche.
        if contains_any(
            local,
            &[
                "subject to achievement",
                "upon achievement of",
                "available at the company's option",
                "available upon",
            ],
        ) && !contains_any(
            local,
            &["funded at closing", "was funded", "drew ", "drawn "],
        ) {
            score -= 10;
        }

        if score > 0 || (amounts.len() == 1 && score >= 0 && !contains_any(local, &["up to "])) {
            let replace = match best {
                None => true,
                Some((best_score, _)) => score > best_score,
            };
            if replace {
                best = Some((score, m));
            }
        }
    }

    best.map(|(_, m)| m)
}

fn pick_proceeds_amount(lower: &str, amounts: &[DollarMatch]) -> Option<(DollarMatch, bool)> {
    // Prefer explicit net proceeds when both gross and net are reported in the same clause.
    let mut best: Option<(i32, DollarMatch, bool)> = None;

    for (idx, &m) in amounts.iter().enumerate() {
        let prev_end = if idx > 0 { amounts[idx - 1].end } else { 0 };
        let next_start = if idx + 1 < amounts.len() {
            amounts[idx + 1].start
        } else {
            lower.len()
        };
        let win_start = floor_char_boundary(lower, m.start.saturating_sub(64).max(prev_end));
        let win_end = ceil_char_boundary(lower, (m.end + 48).min(next_start));
        let before = &lower[win_start..m.start];
        let after = &lower[m.end..win_end];

        let is_net = contains_any(
            before,
            &[
                "net proceeds",
                "net cash proceeds",
                "additional net proceeds",
            ],
        ) || contains_any(after, &["in net proceeds", "of net proceeds"]);

        let is_gross = contains_any(
            before,
            &[
                "gross proceeds",
                "additional gross proceeds",
                "aggregate proceeds",
                "total proceeds",
                "proceeds of",
                "aggregate purchase price",
                "raising ",
                "raised ",
            ],
        ) || contains_any(
            after,
            &[
                "in gross proceeds",
                "of gross proceeds",
                "in aggregate gross proceeds",
                "in proceeds",
            ],
        );

        let is_shelf_cap = contains_any(
            before,
            &[
                "shelf registration",
                "up to ",
                "aggregate offering price of up to",
            ],
        ) && !is_net
            && !is_gross;
        if is_shelf_cap {
            continue;
        }

        let score = if is_net {
            20
        } else if is_gross {
            10
        } else {
            1
        };

        let replace = match best {
            None => true,
            Some((best_score, _, _)) => score > best_score,
        };
        if replace {
            best = Some((score, m, is_net));
        }
    }

    best.map(|(_, m, is_net)| (m, is_net))
}

fn detect_lender_label(lower: &str) -> Option<&'static str> {
    if lower.contains("hercules") {
        Some("Hercules Capital")
    } else if lower.contains("oxford finance") {
        Some("Oxford Finance")
    } else if lower.contains("pharmakon") {
        Some("Pharmakon Advisors")
    } else if lower.contains("k2 healthventures") {
        Some("K2 HealthVentures")
    } else if lower.contains("slr investment") || lower.contains("slr capital") {
        Some("SLR Capital")
    } else if lower.contains("horizon technology") {
        Some("Horizon Technology")
    } else if lower.contains("avenue venture") {
        Some("Avenue Venture")
    } else if lower.contains("silicon valley bank") {
        Some("Silicon Valley Bank")
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Pre-Funded Warrants & Share Structure Extraction
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct ShareCountMatch {
    start: usize,
    end: usize,
    shares: Decimal,
}

fn extract_share_counts(text: &str) -> Vec<ShareCountMatch> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < len {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // Must start at a word/punctuation boundary, and NOT be preceded by `$`, `€`, `£`, or a letter.
        if i > 0 {
            let prev = bytes[i - 1];
            if prev.is_ascii_alphanumeric() || matches!(prev, b'$' | b'.' | b'-' | b'/') {
                i += 1;
                continue;
            }
            // Check `"$ 125"` or `"€ 50"`.
            let back = text[..i].trim_end();
            if back.ends_with('$') || back.ends_with('€') || back.ends_with('£') {
                i += 1;
                continue;
            }
        }

        let start = i;
        let mut dot_seen = false;
        while i < len {
            let b = bytes[i];
            if b.is_ascii_digit() || b == b',' {
                i += 1;
            } else if b == b'.' && !dot_seen && i + 1 < len && bytes[i + 1].is_ascii_digit() {
                dot_seen = true;
                i += 1;
            } else {
                break;
            }
        }
        let num_end = i;

        // Skip percentages (`4.99%`, `9.99%`).
        if num_end < len && bytes[num_end] == b'%' {
            continue;
        }

        let num_str = text[start..num_end].replace(',', "");
        let Ok(base) = Decimal::from_str(&num_str) else {
            continue;
        };

        let mut j = num_end;
        while j < len && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let unit_start = j;
        while j < len && bytes[j].is_ascii_alphabetic() {
            j += 1;
        }
        let unit = text[unit_start..j].to_ascii_lowercase();
        let (scale, end) = match unit.as_str() {
            "billion" | "billions" | "bn" | "b" => (dec!(1_000_000_000), j),
            "million" | "millions" | "mm" | "m" => (dec!(1_000_000), j),
            "thousand" | "thousands" | "k" => (dec!(1_000), j),
            _ => (Decimal::ONE, num_end),
        };

        // Reject if followed by currency / time units.
        let after_end = ceil_char_boundary(text, end.saturating_add(24).min(len));
        let after = text[end..after_end].trim_start().to_ascii_lowercase();
        if after.starts_with("dollars")
            || after.starts_with("usd")
            || after.starts_with("percent")
            || after.starts_with('%')
            || after.starts_with("years")
            || after.starts_with("months")
            || after.starts_with("days")
        {
            continue;
        }

        let Some(shares) = base.checked_mul(scale).map(|d| d.normalize()) else {
            continue;
        };
        if (MIN_WARRANT_SHARES..=MAX_WARRANT_SHARES).contains(&shares) {
            out.push(ShareCountMatch { start, end, shares });
        }
    }

    out
}

fn parse_share_structure_segment(
    segment: &str,
    ctx: &FilingTextContext<'_>,
) -> Option<ShareStructureSignal> {
    let lower = segment.to_ascii_lowercase();
    let pfw_pos = lower
        .find("pre-funded warrant")
        .or_else(|| lower.find("prefunded warrant"))?;

    let counts = extract_share_counts(segment);
    if counts.is_empty() {
        return None;
    }

    // Find the share count closest to "pre-funded warrant(s)" that refers to the PFWs themselves.
    let mut best_pfw: Option<(usize, ShareCountMatch)> = None;
    for &c in &counts {
        let after_pfw = c.start >= pfw_pos && c.start.saturating_sub(pfw_pos) <= 95;
        let before_pfw = pfw_pos >= c.end && pfw_pos.saturating_sub(c.end) <= 40;
        if !after_pfw && !before_pfw {
            continue;
        }

        // If the number is BEFORE "pre-funded warrant", ensure it is NOT describing
        // common stock right before "and pre-funded warrants" (e.g. "11.5M shares of
        // common stock and pre-funded warrants to purchase 23.7M shares").
        if before_pfw {
            let between = &lower[c.end..pfw_pos];
            if contains_any(
                between,
                &["common stock", "common shares", "ordinary shares"],
            ) {
                continue;
            }
        }

        // If AFTER "pre-funded warrant", ensure there isn't a separate "common stock" clause
        // before the number (e.g. "pre-funded warrants and 11.5M shares of common stock").
        if after_pfw {
            let between = &lower[pfw_pos..c.start];
            if between.contains(" and ")
                && !contains_any(
                    between,
                    &[
                        "to purchase",
                        "exercisable",
                        "underlying",
                        "for up to",
                        "representing",
                    ],
                )
            {
                continue;
            }
            // Reject exercise price or par value (already filtered by MIN_WARRANT_SHARES >= 10k).
        }

        let dist = if after_pfw {
            c.start - pfw_pos
        } else {
            pfw_pos - c.end
        };
        let replace = match best_pfw {
            None => true,
            Some((best_dist, _)) => dist < best_dist,
        };
        if replace {
            best_pfw = Some((dist, c));
        }
    }

    let (_, pfw_match) = best_pfw?;

    // Look for an accompanying common-share count in the same segment.
    let mut reported_common: Option<Decimal> = None;
    let mut explicit_fd: Option<Decimal> = None;

    for &c in &counts {
        if c.start == pfw_match.start && c.end == pfw_match.end {
            continue;
        }
        let win_start = floor_char_boundary(&lower, c.start.saturating_sub(48));
        let win_end = ceil_char_boundary(&lower, (c.end + 60).min(lower.len()));
        let before = &lower[win_start..c.start];
        let after = &lower[c.end..win_end];

        if contains_any(
            after,
            &[
                "fully diluted",
                "combined shares",
                "common stock and pre-funded",
                "common shares and pre-funded",
                "shares of common stock and pre-funded",
            ],
        ) || contains_any(
            before,
            &[
                "total of approximately",
                "aggregate of approximately",
                "fully diluted",
            ],
        ) && c.shares > pfw_match.shares
        {
            explicit_fd = Some(c.shares);
            continue;
        }

        if contains_any(
            after,
            &[
                "shares of common stock",
                "common shares",
                "shares of our common stock",
                "ordinary shares",
            ],
        ) && !contains_any(before, &["pre-funded", "prefunded", "underlying"])
        {
            reported_common = Some(c.shares);
        }
    }

    Some(ShareStructureSignal {
        pre_funded_warrant_shares: Some(pfw_match.shares),
        reported_common_shares: reported_common,
        fully_diluted_shares: explicit_fd,
        filing_date: ctx.filing_date,
        accession_number: ctx.accession_number.map(str::to_string),
        evidence: clip_chars(segment, 220),
    })
}

fn merge_share_structure(slot: &mut Option<ShareStructureSignal>, incoming: ShareStructureSignal) {
    match slot {
        None => *slot = Some(incoming),
        Some(existing) => {
            let ex_pfw = existing.pre_funded_warrant_shares.unwrap_or(Decimal::ZERO);
            let in_pfw = incoming.pre_funded_warrant_shares.unwrap_or(Decimal::ZERO);
            // Prefer a segment that discloses both common + PFWs or larger aggregate PFW total.
            let incoming_richer = incoming.reported_common_shares.is_some()
                && existing.reported_common_shares.is_none()
                && in_pfw >= ex_pfw;
            if incoming_richer || in_pfw > ex_pfw {
                *existing = incoming;
            } else {
                if existing.reported_common_shares.is_none() {
                    existing.reported_common_shares = incoming.reported_common_shares;
                }
                if existing.fully_diluted_shares.is_none() {
                    existing.fully_diluted_shares = incoming.fully_diluted_shares;
                }
            }
        }
    }
}

fn amounts_within_pct(a: Decimal, b: Decimal, pct: Decimal) -> bool {
    let hi = a.max(b);
    let lo = a.min(b);
    if hi <= Decimal::ZERO {
        return true;
    }
    let diff = hi - lo;
    diff * dec!(100) <= hi * pct
}

fn push_dedup_within_doc(list: &mut Vec<FinancingEventSignal>, candidate: FinancingEventSignal) {
    for existing in list.iter_mut() {
        if existing.kind == candidate.kind
            && amounts_within_pct(existing.amount, candidate.amount, dec!(15))
        {
            if candidate.is_net_proceeds && !existing.is_net_proceeds {
                *existing = candidate;
            }
            return;
        }
    }
    list.push(candidate);
}

fn deduplicate_across_filings(events: Vec<FinancingEventSignal>) -> Vec<FinancingEventSignal> {
    let mut out: Vec<FinancingEventSignal> = Vec::new();

    for cand in events {
        let mut merged = false;
        for existing in out.iter_mut() {
            let within_window = match (existing.filing_date, cand.filing_date) {
                (Some(d1), Some(d2)) => (d2 - d1).num_days().abs() <= DEDUP_WINDOW_DAYS,
                _ => true,
            };
            if !within_window {
                continue;
            }

            // If a later closing filing reports total offering proceeds *including* greenshoe
            // (typically 10-20% larger than the earlier base offering), supersede the base offering.
            if existing.kind == FinancingEventKind::PublicOffering
                && cand.kind == FinancingEventKind::PublicOffering
                && cand.label.contains("incl. greenshoe")
                && cand.amount >= existing.amount
                && amounts_within_pct(existing.amount, cand.amount, dec!(25))
            {
                *existing = cand.clone();
                merged = true;
                break;
            }

            // Deduplicate pricing + closing announcements of the same offering/greenshoe/debt draw.
            let same_kind_or_equity = existing.kind == cand.kind
                || (existing.adds_debt == cand.adds_debt
                    && matches!(
                        (existing.kind, cand.kind),
                        (
                            FinancingEventKind::PublicOffering,
                            FinancingEventKind::PrivatePlacement
                        ) | (
                            FinancingEventKind::PrivatePlacement,
                            FinancingEventKind::PublicOffering
                        )
                    ));
            if same_kind_or_equity && amounts_within_pct(existing.amount, cand.amount, dec!(15)) {
                // Prefer explicit net proceeds, else later filing (closing over pricing).
                let replace = (cand.is_net_proceeds && !existing.is_net_proceeds)
                    || (cand.is_net_proceeds == existing.is_net_proceeds
                        && cand.filing_date > existing.filing_date);
                if replace {
                    *existing = cand.clone();
                }
                merged = true;
                break;
            }
        }
        if !merged {
            out.push(cand);
        }
    }

    out
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::Currency;
    use crate::engine::research::compute_enterprise_value_usd;
    use crate::ids::AssetId;
    use crate::market_data::FxRates;

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn base_fin(
        cash: Decimal,
        debt: Option<Decimal>,
        burn: Decimal,
        shares: Decimal,
    ) -> BiotechFinancials {
        let mut f = BiotechFinancials::empty(AssetId::new(), "USD");
        f.cash_and_equivalents = Some(cash);
        f.total_debt = debt;
        f.quarterly_operating_burn = Some(burn);
        f.shares_outstanding = Some(shares);
        f.period_end_date = Some(ymd(2026, 9, 30));
        f
    }

    #[test]
    fn detects_pepg_post_quarter_public_offering_and_dedups_pricing_vs_closing() {
        let fin = base_fin(
            dec!(120_000_000),
            Some(dec!(0)),
            dec!(30_000_000),
            dec!(35_000_000),
        );
        let pricing = FilingTextContext {
            plain_text: "PepGen Inc. announced the pricing of an underwritten public offering of common stock for aggregate gross proceeds of approximately $125.0 million, before deducting underwriting discounts. PepGen has also granted the underwriters a 30-day option to purchase up to an additional 15% of the shares.",
            filing_date: Some(ymd(2026, 11, 12)),
            form_type: Some("8-K"),
            accession_number: Some("0001-26-000101"),
            doc_role: "ex99_1",
        };
        let closing = FilingTextContext {
            plain_text: "PepGen Inc. announced the closing of its underwritten public offering, resulting in net proceeds of approximately $117.5 million after deducting underwriting discounts.",
            filing_date: Some(ymd(2026, 11, 14)),
            form_type: Some("8-K"),
            accession_number: Some("0001-26-000105"),
            doc_role: "ex99_1",
        };

        let summary = compute_runway_with_pro_forma(&fin, &[pricing, closing], ymd(2026, 12, 15));
        assert!(summary.cash_is_pro_forma);
        assert!(!summary.cash_is_override);
        assert_eq!(summary.reported_cash, Some(dec!(120_000_000)));
        assert_eq!(summary.pro_forma_cash_delta, Some(dec!(117_500_000)));
        assert_eq!(summary.total_cash, Some(dec!(237_500_000)));
        assert_eq!(summary.post_quarter_financings.len(), 1);
        assert_eq!(
            summary.post_quarter_financings[0].kind,
            FinancingEventKind::PublicOffering
        );
        assert!(summary.post_quarter_financings[0].is_net_proceeds);
        // Reported runway = 237.5M / 30M * 3 = 23.75 -> 23.8m; elapsed ~2.5m -> ~21.3m (Healthy)
        assert_eq!(summary.tier, RunwayTier::Healthy);
    }

    #[test]
    fn detects_adrx_greenshoe_exercise_separately_from_base_offering() {
        let fin = base_fin(dec!(180_000_000), None, dec!(25_000_000), dec!(50_000_000));
        let greenshoe = FilingTextContext {
            plain_text: "On October 18, 2026, the underwriters exercised in full their option to purchase additional shares of common stock, resulting in additional gross proceeds of approximately $62.3 million.",
            filing_date: Some(ymd(2026, 10, 20)),
            form_type: Some("8-K"),
            accession_number: Some("0002-26-000201"),
            doc_role: "primary",
        };

        let summary = compute_runway_with_pro_forma(&fin, &[greenshoe], ymd(2026, 11, 1));
        assert!(summary.cash_is_pro_forma);
        assert_eq!(summary.pro_forma_cash_delta, Some(dec!(62_300_000)));
        assert_eq!(summary.total_cash, Some(dec!(242_300_000)));
        assert_eq!(summary.post_quarter_financings.len(), 1);
        assert_eq!(
            summary.post_quarter_financings[0].kind,
            FinancingEventKind::GreenshoeExercise
        );
    }

    #[test]
    fn detects_avir_hercules_debt_draw_updating_both_cash_and_debt_preserving_ev() {
        let fin = base_fin(
            dec!(100_000_000),
            Some(dec!(10_000_000)),
            dec!(20_000_000),
            dec!(80_000_000),
        );
        let hercules = FilingTextContext {
            plain_text: "Atea Pharmaceuticals entered into a Loan and Security Agreement with Hercules Capital providing for a term loan facility of up to $150.0 million, of which $65.0 million was funded at closing as Tranche 1.",
            filing_date: Some(ymd(2026, 10, 28)),
            form_type: Some("8-K"),
            accession_number: Some("0003-26-000301"),
            doc_role: "primary",
        };

        let summary = compute_runway_with_pro_forma(&fin, &[hercules], ymd(2026, 11, 1));
        assert!(summary.cash_is_pro_forma);
        assert!(summary.debt_is_pro_forma);
        assert_eq!(summary.pro_forma_cash_delta, Some(dec!(65_000_000)));
        assert_eq!(summary.pro_forma_debt_delta, Some(dec!(65_000_000)));
        assert_eq!(summary.total_cash, Some(dec!(165_000_000)));
        assert_eq!(summary.total_debt, Some(dec!(75_000_000)));
        // Net cash stays $90M (165M - 75M == 100M - 10M), while runway extends!
        assert_eq!(summary.net_cash, Some(dec!(90_000_000)));
        assert_eq!(
            summary.post_quarter_financings[0].label,
            "Hercules Capital Draw"
        );
        assert!(summary.post_quarter_financings[0].adds_debt);

        let ev = compute_enterprise_value_usd(
            Some(dec!(300_000_000)),
            Currency::Usd,
            summary.total_cash,
            summary.total_debt,
            Some("USD"),
            &FxRates::default(),
        );
        // EV = 300M - 165M + 75M = 210M (unchanged by debt draw!)
        assert_eq!(ev, Some(dec!(210_000_000.00)));
    }

    #[test]
    fn detects_yarw_prefunded_warrants_and_adjusts_pro_forma_market_cap_and_ev() {
        let fin = base_fin(
            dec!(150_000_000),
            Some(dec!(0)),
            dec!(15_000_000),
            dec!(11_500_000),
        );
        let doc = FilingTextContext {
            plain_text: "Following the reverse merger, the company has 11.5 million shares of common stock outstanding and pre-funded warrants to purchase up to 23.7 million shares of common stock at an exercise price of $0.0001 per share.",
            filing_date: Some(ymd(2026, 10, 15)),
            form_type: Some("8-K"),
            accession_number: Some("0004-26-000401"),
            doc_role: "primary",
        };

        let summary = compute_runway_with_pro_forma(&fin, &[doc], ymd(2026, 11, 1));
        assert_eq!(summary.pre_funded_warrant_shares, Some(dec!(23_700_000)));
        assert_eq!(summary.fully_diluted_shares, Some(dec!(35_200_000)));

        // Yahoo reports basic market cap = $10 * 11.5M = $115M.
        // Pro-forma market cap = $10 * 35.2M = $352M!
        let (eff_mcap, is_pf) = resolve_pro_forma_market_cap(
            Some(dec!(115_000_000)),
            Some(dec!(10.00)),
            Some(&summary),
        );
        assert!(is_pf);
        assert_eq!(eff_mcap, Some(dec!(352_000_000.00)));

        let ev = compute_enterprise_value_usd(
            eff_mcap,
            Currency::Usd,
            summary.total_cash,
            summary.total_debt,
            Some("USD"),
            &FxRates::default(),
        );
        // True EV = $352M - $150M = $202M (instead of misleading -$35M basic EV!)
        assert_eq!(ev, Some(dec!(202_000_000.00)));

        // If Yahoo already reflected the diluted count (~$352M), do NOT double-count.
        let (already_diluted, is_pf_already) = resolve_pro_forma_market_cap(
            Some(dec!(350_000_000)),
            Some(dec!(10.00)),
            Some(&summary),
        );
        assert!(!is_pf_already);
        assert_eq!(already_diluted, Some(dec!(350_000_000)));
    }

    #[test]
    fn ignores_shelf_registrations_milestones_and_pre_quarter_offerings() {
        let fin = base_fin(dec!(200_000_000), None, dec!(20_000_000), dec!(50_000_000));
        let shelf = FilingTextContext {
            plain_text: "The company filed a shelf registration statement on Form S-3 under which it may offer and sell from time to time up to $300 million of common stock. Under the collaboration, the company is eligible to receive up to $500 million in future milestone payments and tiered royalties.",
            filing_date: Some(ymd(2026, 10, 10)),
            form_type: Some("8-K"),
            accession_number: Some("0005-26-000501"),
            doc_role: "primary",
        };
        let pre_quarter = FilingTextContext {
            plain_text: "Completed an underwritten public offering for aggregate gross proceeds of $100 million.",
            filing_date: Some(ymd(2026, 8, 15)), // before period_end_date 2026-09-30!
            form_type: Some("8-K"),
            accession_number: Some("0005-26-000400"),
            doc_role: "ex99_1",
        };

        let summary = compute_runway_with_pro_forma(&fin, &[shelf, pre_quarter], ymd(2026, 11, 1));
        assert!(!summary.cash_is_pro_forma);
        assert!(summary.post_quarter_financings.is_empty());
        assert_eq!(summary.total_cash, Some(dec!(200_000_000)));
    }

    #[test]
    fn manual_override_cash_takes_precedence_while_still_surfacing_events() {
        let mut fin = base_fin(dec!(100_000_000), None, dec!(20_000_000), dec!(40_000_000));
        fin.override_cash = Some(dec!(250_000_000));
        let offering = FilingTextContext {
            plain_text: "Closed its underwritten public offering for net proceeds of $115 million.",
            filing_date: Some(ymd(2026, 10, 20)),
            form_type: Some("8-K"),
            accession_number: Some("0006-26-000601"),
            doc_role: "ex99_1",
        };

        let summary = compute_runway_with_pro_forma(&fin, &[offering], ymd(2026, 11, 1));
        assert!(summary.cash_is_override);
        assert!(!summary.cash_is_pro_forma);
        assert_eq!(summary.total_cash, Some(dec!(250_000_000)));
        assert_eq!(summary.post_quarter_financings.len(), 1);
    }

    #[test]
    fn handles_utf8_punctuation_non_usd_currency_in_quarter_recap_and_exercised_pfw() {
        // 1. Multi-byte UTF-8 punctuation right after dollar/share numbers must never panic.
        let fin_usd = base_fin(dec!(100_000_000), None, dec!(20_000_000), dec!(11_500_000));
        let utf8_doc = FilingTextContext {
            plain_text: "Closed its underwritten public offering for net proceeds of $80 million—expected to fund operations—and issued pre-funded warrants to purchase 15 million—or 15,000,000—shares of common stock.",
            filing_date: Some(ymd(2026, 10, 20)),
            form_type: Some("8-K"),
            accession_number: Some("0007-26-000701"),
            doc_role: "ex99_1",
        };
        let utf8_sum = compute_runway_with_pro_forma(&fin_usd, &[utf8_doc], ymd(2026, 11, 1));
        assert_eq!(utf8_sum.pro_forma_cash_delta, Some(dec!(80_000_000)));
        assert_eq!(utf8_sum.pre_funded_warrant_shares, Some(dec!(15_000_000)));

        // 2. Non-USD reporting currency (EUR): surfaces USD offering event without corrupting EUR cash 1:1.
        let mut fin_eur = BiotechFinancials::empty(AssetId::new(), "EUR");
        fin_eur.cash_and_equivalents = Some(dec!(200_000_000));
        fin_eur.quarterly_operating_burn = Some(dec!(20_000_000));
        fin_eur.period_end_date = Some(ymd(2026, 9, 30));
        let eur_sum = compute_runway_with_pro_forma(&fin_eur, &[utf8_doc], ymd(2026, 11, 1));
        assert!(!eur_sum.cash_is_pro_forma);
        assert_eq!(eur_sum.total_cash, Some(dec!(200_000_000)));
        assert_eq!(eur_sum.post_quarter_financings.len(), 1);

        // 3. Earnings 8-K recapping an in-quarter financing is ignored (already in Q3 XBRL cash).
        let earnings_recap = FilingTextContext {
            plain_text: "During the third quarter of 2026, the company sold shares under its ATM offering for gross proceeds of $50 million.",
            filing_date: Some(ymd(2026, 11, 5)),
            form_type: Some("8-K"),
            accession_number: Some("0007-26-000702"),
            doc_role: "ex99_1",
        };
        let recap_sum =
            compute_runway_with_pro_forma(&fin_usd, &[earnings_recap], ymd(2026, 11, 10));
        assert!(!recap_sum.cash_is_pro_forma);
        assert!(recap_sum.post_quarter_financings.is_empty());

        // 4. Stale PFWs from an older 10-K are NOT double-counted once newer XBRL shares reflect exercise.
        let mut fin_exercised =
            base_fin(dec!(150_000_000), None, dec!(15_000_000), dec!(35_200_000));
        fin_exercised.period_end_date = Some(ymd(2026, 9, 30));
        let old_10k = FilingTextContext {
            plain_text: "As of year end, there were 11.5 million shares of common stock outstanding and pre-funded warrants to purchase up to 23.7 million shares of common stock.",
            filing_date: Some(ymd(2026, 3, 15)),
            form_type: Some("10-K"),
            accession_number: Some("0007-26-000100"),
            doc_role: "business_summary",
        };
        let ex_sum = compute_runway_with_pro_forma(&fin_exercised, &[old_10k], ymd(2026, 11, 1));
        assert_eq!(ex_sum.pre_funded_warrant_shares, None);
        assert_eq!(ex_sum.fully_diluted_shares, None);
    }
}
