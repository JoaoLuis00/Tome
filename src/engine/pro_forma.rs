//! Post-quarter financing, debt-draw, pre-funded warrant extraction, and pro-forma runway/MCap adjustments.

use std::collections::HashMap;
use std::str::FromStr;

use chrono::{Duration, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, dec};

use crate::domain::research::{
    BiotechFinancials, CachedSecFilingDocument, FinancingEventKind, FinancingEventKind::*,
    FinancingEventSignal, RunwayStatus, RunwaySummary, RunwayTier, ShareStructureSignal,
};
use crate::engine::math::{clip_chars, has_pipe, pick, starts_pipe};
use crate::engine::research::compute_runway;

const MIN_FIN_USD: Decimal = dec!(1_000_000);
const MAX_USD_OR_SH: Decimal = dec!(50_000_000_000);
const MIN_PFW_SH: Decimal = dec!(10_000);

#[derive(Debug, Clone, Copy)]
pub struct FilingTextContext<'a> {
    pub plain_text: &'a str,
    pub filing_date: Option<NaiveDate>,
    pub form_type: Option<&'a str>,
    pub accession_number: Option<&'a str>,
    pub doc_role: &'a str,
}

impl<'a> FilingTextContext<'a> {
    pub fn from_cached(d: &'a CachedSecFilingDocument) -> Self {
        Self {
            plain_text: &d.document.plain_text,
            filing_date: d.filing_date,
            form_type: d
                .form_type
                .as_deref()
                .or(Some(d.document.doc_type.as_str())),
            accession_number: Some(d.document.accession_number.as_str()),
            doc_role: &d.document.doc_role,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProFormaAdjustments {
    pub post_quarter_financings: Vec<FinancingEventSignal>,
    pub cash_delta: Decimal,
    pub debt_delta: Decimal,
    pub latest_financing_date: Option<NaiveDate>,
    pub share_structure: Option<ShareStructureSignal>,
    pub effective_fully_diluted_shares: Option<Decimal>,
}

pub fn extract_financing_signals(
    ctx: &FilingTextContext<'_>,
) -> (Vec<FinancingEventSignal>, Option<ShareStructureSignal>) {
    if is_ownership_only_form(ctx.form_type) {
        return (Vec::new(), None);
    }
    let (mut events, mut best_share) = (Vec::new(), None);
    for seg in iter_clean_segments(ctx.plain_text) {
        if let Some(ev) = parse_financing_event_segment(seg, ctx) {
            push_dedup_within_doc(&mut events, ev);
        }
        if let Some(sh) = parse_share_structure_segment(seg, ctx) {
            merge_share_structure(&mut best_share, sh);
        }
    }
    (events, best_share)
}

pub fn compute_pro_forma_adjustments(
    fin: &BiotechFinancials,
    docs: &[FilingTextContext<'_>],
) -> ProFormaAdjustments {
    if docs.is_empty() {
        return ProFormaAdjustments::default();
    }
    let newest = docs.iter().filter_map(|d| d.filing_date).max();
    let mut by_acc: HashMap<String, Vec<FinancingEventSignal>> = HashMap::new();
    let (mut unkeyed, mut share_cands) = (Vec::new(), Vec::new());

    for ctx in docs.iter().filter(|d| !is_ownership_only_form(d.form_type)) {
        let (doc_ev, doc_sh) = extract_financing_signals(ctx);
        if let Some(sh) = doc_sh {
            let prio = match ctx.doc_role {
                "business_summary" => 3,
                "ex99_1" => 2,
                "primary" => 1,
                _ => 0,
            };
            share_cands.push((ctx.filing_date, prio, sh));
        }
        let post_q = match (fin.period_end_date, ctx.filing_date) {
            (Some(ped), Some(fd)) => fd > ped && (fd - ped).num_days() <= 550,
            (None, Some(fd)) => newest.is_none_or(|l| (l - fd).num_days() <= 365),
            (None, None) => true,
            (Some(_), None) => false,
        };
        if !post_q {
            continue;
        }
        for ev in doc_ev {
            if let Some(acc) = ev.accession_number.clone() {
                push_dedup_within_doc(by_acc.entry(acc).or_default(), ev);
            } else {
                unkeyed.push(ev);
            }
        }
    }

    let mut all: Vec<_> = by_acc.into_values().flatten().chain(unkeyed).collect();
    all.sort_by(|a, b| {
        a.filing_date
            .cmp(&b.filing_date)
            .then_with(|| a.accession_number.cmp(&b.accession_number))
            .then_with(|| a.amount.cmp(&b.amount))
    });
    let deduped = deduplicate_across_filings(all);

    let (mut cash_delta, mut debt_delta, mut latest_financing_date) =
        (Decimal::ZERO, Decimal::ZERO, None::<NaiveDate>);
    for ev in &deduped {
        cash_delta = cash_delta.checked_add(ev.amount).unwrap_or(cash_delta);
        if ev.adds_debt {
            debt_delta = debt_delta.checked_add(ev.amount).unwrap_or(debt_delta);
        }
        if let Some(fd) = ev.filing_date {
            latest_financing_date = Some(latest_financing_date.map_or(fd, |p| p.max(fd)));
        }
    }

    share_cands.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut share_structure = share_cands.into_iter().next().map(|(_, _, sh)| sh);
    if let (Some(sh), Some(ped), Some(xbrl)) = (
        share_structure.as_ref(),
        fin.period_end_date,
        fin.shares_outstanding,
    ) && let (Some(sd), Some(pfw), Some(rep)) = (
        sh.filing_date,
        sh.pre_funded_warrant_shares,
        sh.reported_common_shares,
    ) && sd < ped
        && pfw > Decimal::ZERO
        && rep > Decimal::ZERO
        && (xbrl >= rep + pfw * dec!(0.85) || xbrl >= rep.checked_add(pfw).unwrap_or(rep))
    {
        share_structure = None;
    }

    let effective_fully_diluted_shares = share_structure.as_ref().and_then(|sh| {
        let pfw = sh.pre_funded_warrant_shares.unwrap_or(Decimal::ZERO);
        let common = match (fin.shares_outstanding, sh.reported_common_shares) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let calc = (pfw > Decimal::ZERO)
            .then(|| common.and_then(|c| c.checked_add(pfw)))
            .flatten();
        match (sh.fully_diluted_shares, calc) {
            (Some(e), Some(c)) => Some(e.max(c)),
            (e, c) => e.or(c),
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

pub fn compute_runway_with_pro_forma(
    fin: &BiotechFinancials,
    docs: &[FilingTextContext<'_>],
    today: NaiveDate,
) -> RunwaySummary {
    let mut s = compute_runway(fin, today);
    let pf = compute_pro_forma_adjustments(fin, docs);
    if let Some(ref sh) = pf.share_structure {
        (s.pre_funded_warrant_shares, s.fully_diluted_shares) = (
            sh.pre_funded_warrant_shares,
            pf.effective_fully_diluted_shares,
        );
        if !sh.evidence.is_empty() {
            s.share_structure_note = Some(sh.evidence.clone());
        }
    }
    s.post_quarter_financings = pf.post_quarter_financings;
    if pf.cash_delta > Decimal::ZERO {
        s.pro_forma_cash_delta = Some(pf.cash_delta);
    }
    if pf.debt_delta > Decimal::ZERO {
        s.pro_forma_debt_delta = Some(pf.debt_delta);
    }

    let usd = fin.reporting_currency.trim().is_empty()
        || fin.reporting_currency.trim().eq_ignore_ascii_case("USD");
    let (apply_c, apply_d) = (
        usd && fin.override_cash.is_none() && pf.cash_delta > Decimal::ZERO,
        usd && fin.override_debt.is_none() && pf.debt_delta > Decimal::ZERO,
    );
    if !apply_c && !apply_d {
        return s;
    }

    if apply_c {
        let base = s.total_cash;
        s.reported_cash = base;
        s.total_cash = Some(
            base.and_then(|c| c.checked_add(pf.cash_delta))
                .unwrap_or(pf.cash_delta),
        );
        s.cash_is_pro_forma = true;
        if base.is_none() && s.anchor_date.is_none() {
            s.anchor_date = pf.latest_financing_date;
        }
    }
    if apply_d {
        s.total_debt = s
            .total_debt
            .unwrap_or(Decimal::ZERO)
            .checked_add(pf.debt_delta);
        s.debt_is_pro_forma = true;
    }
    s.net_cash = s
        .total_cash
        .and_then(|c| c.checked_sub(s.total_debt.unwrap_or(Decimal::ZERO)));

    if apply_c
        && s.status == RunwayStatus::Burning
        && let (Some(cash), Some(burn)) = (
            s.total_cash,
            s.effective_quarterly_burn.filter(|&b| b > Decimal::ZERO),
        )
    {
        let anchor = s.anchor_date.unwrap_or(today);
        let days = (today - anchor).num_days().max(0);
        let raw_el = Decimal::from(days)
            .checked_div(dec!(30.4375))
            .unwrap_or(Decimal::ZERO);
        s.elapsed_months = (days > 0).then(|| {
            let mut d = raw_el.round_dp(1);
            d.rescale(1);
            d
        });
        let raw_rep = if cash <= Decimal::ZERO {
            Some(Decimal::ZERO)
        } else {
            cash.checked_mul(dec!(3)).and_then(|n| n.checked_div(burn))
        };
        if let Some(rr) = raw_rep {
            let mut rep = rr.round_dp(1);
            rep.rescale(1);
            let mut rem = rr
                .checked_sub(raw_el)
                .unwrap_or(Decimal::ZERO)
                .max(Decimal::ZERO)
                .round_dp(1);
            rem.rescale(1);
            s.tier = if rem < dec!(12) {
                RunwayTier::Critical
            } else {
                pick(rem < dec!(18), RunwayTier::Watch, RunwayTier::Healthy)
            };
            s.cash_out_date = (rep <= dec!(600))
                .then(|| {
                    rep.checked_mul(dec!(30.4375))
                        .and_then(|d| d.round().to_i64())
                        .and_then(|d| anchor.checked_add_signed(Duration::days(d)))
                })
                .flatten();
            (s.runway_months, s.reported_runway_months) = (Some(rem), Some(rep));
        }
    }
    s
}

pub fn resolve_pro_forma_market_cap(
    reported_market_cap: Option<Decimal>,
    spot_price: Option<Decimal>,
    runway: Option<&RunwaySummary>,
) -> (Option<Decimal>, bool) {
    let Some(fd) = runway
        .and_then(|r| r.fully_diluted_shares)
        .filter(|&f| f > Decimal::ZERO)
    else {
        return (reported_market_cap, false);
    };
    let r = runway.unwrap();
    let has_pfw = r
        .pre_funded_warrant_shares
        .is_some_and(|p| p > Decimal::ZERO);
    let exceeds = r
        .shares_outstanding
        .is_some_and(|b| b > Decimal::ZERO && fd > b * dec!(1.05));
    if !has_pfw && !exceeds {
        return (reported_market_cap, false);
    }
    if let Some(px) = spot_price.filter(|&p| p > Decimal::ZERO)
        && let Some(pf_mc) = px.checked_mul(fd).map(|v| v.round_dp(2))
    {
        if let Some(rep) = reported_market_cap.filter(|&m| m > Decimal::ZERO)
            && let Some(imp) = rep.checked_div(px)
            && fd <= imp * dec!(1.05)
        {
            return (reported_market_cap, false);
        }
        return (Some(pf_mc), true);
    }
    if let (Some(rep), Some(basic)) = (
        reported_market_cap.filter(|&m| m > Decimal::ZERO),
        r.shares_outstanding.filter(|&b| b > Decimal::ZERO),
    ) && fd > basic * dec!(1.05)
        && let Some(scaled) = rep
            .checked_mul(fd)
            .and_then(|n| n.checked_div(basic))
            .map(|v| v.round_dp(2))
    {
        return (Some(scaled), true);
    }
    (reported_market_cap, false)
}

fn is_ownership_only_form(ft: Option<&str>) -> bool {
    ft.is_some_and(|f| {
        let up = f.trim().to_ascii_uppercase();
        starts_pipe(&up, "SC 13|SCHEDULE 13|13F")
            || matches!(up.as_str(), "3" | "4" | "5" | "3/A" | "4/A" | "5/A")
    })
}

fn iter_clean_segments(plain_text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for line in plain_text.lines().map(str::trim).filter(|l| l.len() >= 16) {
        if line.len() <= 280 {
            out.push(line);
            continue;
        }
        let (b, mut st, mut i) = (line.as_bytes(), 0usize, 0usize);
        while i + 2 < b.len() {
            if b[i] == b'.' && b[i + 1] == b' ' && b[i + 2].is_ascii_uppercase() {
                let sl = line[st..=i].to_ascii_lowercase();
                if i + 1 - st >= 24
                    && !"inc.|corp.|ltd.|u.s.|no.|sec.|approx.|co.|dr."
                        .split('|')
                        .any(|a| sl.ends_with(a))
                {
                    let seg = line[st..=i].trim();
                    if seg.len() >= 16 {
                        out.push(seg);
                    }
                    st = i + 2;
                    i += 2;
                    continue;
                }
            }
            i += 1;
        }
        let tail = line[st..].trim();
        if tail.len() >= 16 {
            out.push(tail);
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct ScaledNum {
    start: usize,
    end: usize,
    value: Decimal,
}

fn scan_number_and_unit(text: &str, b: &[u8], mut i: usize) -> Option<(usize, Decimal, usize)> {
    let (len, ns, mut has_d, mut dot) = (b.len(), i, false, false);
    while i < len {
        if b[i].is_ascii_digit() {
            has_d = true;
            i += 1;
        } else if b[i] == b',' && has_d {
            i += 1;
        } else if b[i] == b'.' && !dot && i + 1 < len && b[i + 1].is_ascii_digit() {
            dot = true;
            i += 1;
        } else {
            break;
        }
    }
    if !has_d {
        return None;
    }
    let ne = i;
    let base = Decimal::from_str(&text[ns..ne].replace(',', "")).ok()?;
    let mut j = ne;
    while j < len && b[j].is_ascii_whitespace() {
        j += 1;
    }
    let u0 = j;
    while j < len && b[j].is_ascii_alphabetic() {
        j += 1;
    }
    let (sc, end) = match text[u0..j].to_ascii_lowercase().as_str() {
        "billion" | "billions" | "bn" | "b" => (dec!(1_000_000_000), j),
        "million" | "millions" | "mm" | "m" => (dec!(1_000_000), j),
        "thousand" | "thousands" | "k" => (dec!(1_000), j),
        _ => (Decimal::ONE, ne),
    };
    Some((ne, base.checked_mul(sc)?.normalize(), end))
}

fn extract_dollar_amounts(text: &str) -> Vec<ScaledNum> {
    let (b, mut out, mut i) = (text.as_bytes(), Vec::new(), 0usize);
    while i < b.len() {
        if b[i] != b'$' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some((ne, value, end)) = scan_number_and_unit(text, b, i) else {
            continue;
        };
        i = ne;
        let aft = text[end..ceil_char(text, (end + 28).min(b.len()))].to_ascii_lowercase();
        if !starts_pipe(
            &aft,
            " per share|/share| per warrant| per pre-funded| per unit| per ads",
        ) && (MIN_FIN_USD..=MAX_USD_OR_SH).contains(&value)
        {
            out.push(ScaledNum { start, end, value });
        }
    }
    out
}

fn mk_event(
    kind: FinancingEventKind,
    amount: Decimal,
    is_net_proceeds: bool,
    adds_debt: bool,
    ctx: &FilingTextContext<'_>,
    label: impl Into<String>,
    seg: &str,
) -> FinancingEventSignal {
    FinancingEventSignal {
        kind,
        amount,
        is_net_proceeds,
        adds_debt,
        filing_date: ctx.filing_date,
        form_type: ctx.form_type.map(str::to_string),
        accession_number: ctx.accession_number.map(str::to_string),
        label: label.into(),
        evidence: clip_chars(seg, 220),
    }
}

fn parse_financing_event_segment(
    seg: &str,
    ctx: &FilingTextContext<'_>,
) -> Option<FinancingEventSignal> {
    let lo = seg.to_ascii_lowercase();
    if has_pipe(
        &lo,
        "share repurchase|stock repurchase|buyback program|eligible to receive|potential milestone|future milestone|milestone payment|milestone payments|royalty|royalties|market capitalization|research and development expenses|general and administrative expenses|net loss was|net loss of",
    ) {
        return None;
    }
    if has_pipe(
        &lo,
        "during the first quarter|during the second quarter|during the third quarter|during the fourth quarter|in the first quarter|in the second quarter|in the third quarter|in the fourth quarter|during the three months ended|during the six months ended|during the nine months ended|for the three months ended|for the nine months ended|for the quarter ended|during q1 |during q2 |during q3 |during q4 ",
    ) && !has_pipe(
        &lo,
        "subsequent to|after quarter end|after the quarter|following the quarter|post-quarter",
    ) {
        return None;
    }
    let amts = extract_dollar_amounts(seg);
    if amts.is_empty() {
        return None;
    }

    if has_pipe(
        &lo,
        "term loan|loan and security agreement|credit facility|credit agreement|debt facility|venture debt|senior secured loan|hercules|oxford finance|pharmakon|k2 healthventures|slr investment|horizon technology|avenue venture|silicon valley bank",
    ) && has_pipe(
        &lo,
        "funded at closing|funded upon closing|initial tranche|tranche 1|tranche a|tranche b|tranche 2|tranche 3|drew |drawn|drawdown|draw down|borrowed|initial funding|initial draw|closing draw|funded an initial|funded $|funded approximately",
    ) && let Some(dr) = pick_debt_draw_amount(&lo, &amts)
    {
        let lenders = "hercules:Hercules Capital|oxford finance:Oxford Finance|pharmakon:Pharmakon Advisors|k2 healthventures:K2 HealthVentures|slr investment:SLR Capital|slr capital:SLR Capital|horizon technology:Horizon Technology|avenue venture:Avenue Venture|silicon valley bank:Silicon Valley Bank";
        let lnd = lenders
            .split('|')
            .filter_map(|p| p.split_once(':'))
            .find(|(k, _)| lo.contains(k))
            .map_or("Term Loan Facility", |(_, l)| l);
        return Some(mk_event(
            DebtFacilityDraw,
            dr.value,
            false,
            true,
            ctx,
            format!("{lnd} Draw"),
            seg,
        ));
    }

    let is_shelf = has_pipe(
        &lo,
        "shelf registration|universal shelf|from time to time|may offer and sell|aggregate offering price of up to|registering the resale|resale of up to|for the sale of up to",
    );
    let has_done = has_pipe(
        &lo,
        "received gross proceeds|received net proceeds|resulting in gross proceeds|resulting in net proceeds|resulting in additional gross proceeds|resulting in additional net proceeds|aggregate gross proceeds of|aggregate net proceeds of|gross proceeds of|net proceeds of|sold an aggregate|issued and sold",
    );
    if is_shelf && !has_done {
        return None;
    }

    let mentions_gs = has_pipe(
        &lo,
        "greenshoe|overallotment|over-allotment|option to purchase additional|underwriters' option|underwriters’ option|underwriter's option|exercised in full their option|exercised their option to purchase|full exercise of the underwriters|partial exercise of the underwriters",
    );
    let granted_only = has_pipe(
        &lo,
        "granted the underwriters a 30-day option|granted the underwriters an option|has granted the underwriters|30-day option to purchase",
    ) && !has_pipe(&lo, "exercised|exercise of");
    if mentions_gs
        && !granted_only
        && has_pipe(
            &lo,
            "exercised|exercise of|additional gross proceeds|additional net proceeds|greenshoe",
        )
        && has_pipe(
            &lo,
            "proceeds|raising|raised|received|aggregate purchase price",
        )
    {
        let inc_base = has_pipe(
            &lo,
            "including the full exercise|including full exercise|including the exercise|including partial exercise|inclusive of the|total gross proceeds|total net proceeds",
        ) && has_pipe(&lo, "public offering|underwritten|ipo");
        let (pk, is_net) = pick_proceeds_amount(&lo, &amts)?;
        let (k, l) = pick(
            inc_base,
            (PublicOffering, "Public Offering (incl. greenshoe)"),
            (GreenshoeExercise, "Greenshoe / Over-allotment"),
        );
        return Some(mk_event(k, pk.value, is_net, false, ctx, l, seg));
    }

    if !has_pipe(
        &lo,
        "gross proceeds|net proceeds|aggregate proceeds|total proceeds|proceeds of approximately|proceeds of $|raising approximately|raised approximately|raised $|aggregate purchase price of",
    ) {
        return None;
    }
    let (kind, label) = if has_pipe(
        &lo,
        "public offering|underwritten offering|registered direct|follow-on offering|initial public offering",
    ) {
        (PublicOffering, "Public Offering")
    } else if has_pipe(
        &lo,
        "private placement|pipe financing|pipe offering|securities purchase agreement|private investment in public equity|concurrent private placement",
    ) {
        (PrivatePlacement, "Private Placement / PIPE")
    } else if has_pipe(
        &lo,
        "at-the-market|atm offering|atm facility|atm program|sales agreement",
    ) && has_done
    {
        (AtmProceeds, "ATM Equity Sales")
    } else {
        return None;
    };
    let (pk, is_net) = pick_proceeds_amount(&lo, &amts)?;
    Some(mk_event(kind, pk.value, is_net, false, ctx, label, seg))
}

fn amount_windows<'a>(
    lo: &'a str,
    amts: &[ScaledNum],
    bp: usize,
    ap: usize,
) -> Vec<(ScaledNum, &'a str, &'a str, &'a str)> {
    amts.iter()
        .enumerate()
        .map(|(i, &m)| {
            let pe = if i > 0 { amts[i - 1].end } else { 0 };
            let ns = amts.get(i + 1).map_or(lo.len(), |n| n.start);
            let (ws, we) = (
                floor_char(lo, m.start.saturating_sub(bp).max(pe)),
                ceil_char(lo, (m.end + ap).min(ns)),
            );
            (m, &lo[ws..m.start], &lo[m.end..we], &lo[ws..we])
        })
        .collect()
}

fn pick_debt_draw_amount(lo: &str, amts: &[ScaledNum]) -> Option<ScaledNum> {
    let mut best: Option<(i32, ScaledNum)> = None;
    for (m, bef, aft, loc) in amount_windows(lo, amts, 55, 55) {
        let mut sc = 0i32;
        if has_pipe(
            aft,
            "funded at closing|funded upon closing|was funded|funded initially|drawn at closing|drawn upon closing|was drawn|borrowed at closing",
        ) || has_pipe(
            bef,
            "initial tranche of|tranche 1 of|tranche a of|tranche b of|initial funding of|initial draw of|funded an initial|funded |drew |drawn |drawdown of|draw down of|borrowed |received ",
        ) {
            sc += 10;
        }
        if has_pipe(
            bef,
            "up to |aggregate principal amount of up to|facility of up to|facility of |total commitment of|additional |remaining ",
        ) || has_pipe(
            aft,
            "term loan facility|credit facility|loan facility|debt facility|available upon|subject to",
        ) {
            sc -= 8;
        }
        if has_pipe(
            loc,
            "subject to achievement|upon achievement of|available at the company's option|available upon",
        ) && !has_pipe(loc, "funded at closing|was funded|drew |drawn ")
        {
            sc -= 10;
        }
        if (sc > 0 || (amts.len() == 1 && sc >= 0 && !loc.contains("up to ")))
            && best.is_none_or(|(bs, _)| sc > bs)
        {
            best = Some((sc, m));
        }
    }
    best.map(|(_, m)| m)
}

fn pick_proceeds_amount(lo: &str, amts: &[ScaledNum]) -> Option<(ScaledNum, bool)> {
    let mut best: Option<(i32, ScaledNum, bool)> = None;
    for (m, bef, aft, _) in amount_windows(lo, amts, 64, 48) {
        let is_net = has_pipe(
            bef,
            "net proceeds|net cash proceeds|additional net proceeds",
        ) || has_pipe(aft, "in net proceeds|of net proceeds");
        let is_gr = has_pipe(
            bef,
            "gross proceeds|additional gross proceeds|aggregate proceeds|total proceeds|proceeds of|aggregate purchase price|raising |raised ",
        ) || has_pipe(
            aft,
            "in gross proceeds|of gross proceeds|in aggregate gross proceeds|in proceeds",
        );
        if !is_net
            && !is_gr
            && has_pipe(
                bef,
                "shelf registration|up to |aggregate offering price of up to",
            )
        {
            continue;
        }
        let sc = if is_net { 20 } else { pick(is_gr, 10, 1) };
        if best.is_none_or(|(bs, _, _)| sc > bs) {
            best = Some((sc, m, is_net));
        }
    }
    best.map(|(_, m, n)| (m, n))
}

fn extract_share_counts(text: &str) -> Vec<ScaledNum> {
    let (b, mut out, mut i) = (text.as_bytes(), Vec::new(), 0usize);
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        if i > 0 {
            let (pv, bk) = (b[i - 1], text[..i].trim_end());
            if pv.is_ascii_alphanumeric()
                || matches!(pv, b'$' | b'.' | b'-' | b'/')
                || bk.ends_with(['$', '€', '£'])
            {
                i += 1;
                continue;
            }
        }
        let start = i;
        let Some((ne, value, end)) = scan_number_and_unit(text, b, i) else {
            i += 1;
            continue;
        };
        i = ne;
        if ne < b.len() && b[ne] == b'%' {
            continue;
        }
        let aft = text[end..ceil_char(text, (end + 24).min(b.len()))]
            .trim_start()
            .to_ascii_lowercase();
        if !starts_pipe(&aft, "dollars|usd|percent|%|years|months|days")
            && (MIN_PFW_SH..=MAX_USD_OR_SH).contains(&value)
        {
            out.push(ScaledNum { start, end, value });
        }
    }
    out
}

fn parse_share_structure_segment(
    seg: &str,
    ctx: &FilingTextContext<'_>,
) -> Option<ShareStructureSignal> {
    let lo = seg.to_ascii_lowercase();
    let pfw_p = lo
        .find("pre-funded warrant")
        .or_else(|| lo.find("prefunded warrant"))?;
    let counts = extract_share_counts(seg);
    let mut best_pfw: Option<(usize, ScaledNum)> = None;
    for &c in &counts {
        let (aft, bef) = (
            c.start >= pfw_p && c.start - pfw_p <= 95,
            pfw_p >= c.end && pfw_p - c.end <= 40,
        );
        if (!aft && !bef)
            || (bef
                && has_pipe(
                    &lo[c.end..pfw_p],
                    "common stock|common shares|ordinary shares",
                ))
            || (aft
                && lo[pfw_p..c.start].contains(" and ")
                && !has_pipe(
                    &lo[pfw_p..c.start],
                    "to purchase|exercisable|underlying|for up to|representing",
                ))
        {
            continue;
        }
        let d = pick(
            aft,
            c.start.saturating_sub(pfw_p),
            pfw_p.saturating_sub(c.end),
        );
        if best_pfw.is_none_or(|(bd, _)| d < bd) {
            best_pfw = Some((d, c));
        }
    }
    let (_, pfw_m) = best_pfw?;
    let (mut rep_c, mut exp_fd) = (None, None);
    for &c in counts
        .iter()
        .filter(|c| (c.start, c.end) != (pfw_m.start, pfw_m.end))
    {
        let bef = &lo[floor_char(&lo, c.start.saturating_sub(48))..c.start];
        let aft = &lo[c.end..ceil_char(&lo, (c.end + 60).min(lo.len()))];
        if has_pipe(
            aft,
            "fully diluted|combined shares|common stock and pre-funded|common shares and pre-funded|shares of common stock and pre-funded",
        ) || (has_pipe(
            bef,
            "total of approximately|aggregate of approximately|fully diluted",
        ) && c.value > pfw_m.value)
        {
            exp_fd = Some(c.value);
        } else if has_pipe(
            aft,
            "shares of common stock|common shares|shares of our common stock|ordinary shares",
        ) && !has_pipe(bef, "pre-funded|prefunded|underlying")
        {
            rep_c = Some(c.value);
        }
    }
    Some(ShareStructureSignal {
        pre_funded_warrant_shares: Some(pfw_m.value),
        reported_common_shares: rep_c,
        fully_diluted_shares: exp_fd,
        filing_date: ctx.filing_date,
        accession_number: ctx.accession_number.map(str::to_string),
        evidence: clip_chars(seg, 220),
    })
}

fn merge_share_structure(slot: &mut Option<ShareStructureSignal>, inc: ShareStructureSignal) {
    match slot {
        None => *slot = Some(inc),
        Some(ex) => {
            let (ep, ip) = (
                ex.pre_funded_warrant_shares.unwrap_or(Decimal::ZERO),
                inc.pre_funded_warrant_shares.unwrap_or(Decimal::ZERO),
            );
            if (inc.reported_common_shares.is_some()
                && ex.reported_common_shares.is_none()
                && ip >= ep)
                || ip > ep
            {
                *ex = inc;
            } else {
                ex.reported_common_shares =
                    ex.reported_common_shares.or(inc.reported_common_shares);
                ex.fully_diluted_shares = ex.fully_diluted_shares.or(inc.fully_diluted_shares);
            }
        }
    }
}

fn within_pct(a: Decimal, b: Decimal, pct: Decimal) -> bool {
    let hi = a.max(b);
    hi <= Decimal::ZERO || (hi - a.min(b)) * dec!(100) <= hi * pct
}

fn push_dedup_within_doc(list: &mut Vec<FinancingEventSignal>, cand: FinancingEventSignal) {
    if let Some(ex) = list
        .iter_mut()
        .find(|e| e.kind == cand.kind && within_pct(e.amount, cand.amount, dec!(15)))
    {
        if cand.is_net_proceeds && !ex.is_net_proceeds {
            *ex = cand;
        }
    } else {
        list.push(cand);
    }
}

fn deduplicate_across_filings(events: Vec<FinancingEventSignal>) -> Vec<FinancingEventSignal> {
    let mut out: Vec<FinancingEventSignal> = Vec::new();
    let is_gs_sup = |e: &FinancingEventSignal, c: &FinancingEventSignal| {
        e.kind == PublicOffering
            && c.kind == PublicOffering
            && c.label.contains("incl. greenshoe")
            && c.amount >= e.amount
            && within_pct(e.amount, c.amount, dec!(25))
    };
    for cand in events {
        if let Some(ex) = out.iter_mut().find(|ex| {
            let in_w = matches!((ex.filing_date, cand.filing_date), (Some(d1), Some(d2)) if (d2 - d1).num_days().abs() <= 21) || ex.filing_date.is_none() || cand.filing_date.is_none();
            let same = ex.kind == cand.kind || (ex.adds_debt == cand.adds_debt && matches!((ex.kind, cand.kind), (PublicOffering, PrivatePlacement) | (PrivatePlacement, PublicOffering)));
            in_w && (is_gs_sup(ex, &cand) || (same && within_pct(ex.amount, cand.amount, dec!(15))))
        }) {
            if is_gs_sup(ex, &cand) || (cand.is_net_proceeds && !ex.is_net_proceeds) || (cand.is_net_proceeds == ex.is_net_proceeds && cand.filing_date > ex.filing_date) {
                *ex = cand;
            }
        } else {
            out.push(cand);
        }
    }
    out
}

fn floor_char(s: &str, idx: usize) -> usize {
    (0..=idx.min(s.len()))
        .rfind(|&k| s.is_char_boundary(k))
        .unwrap_or(0)
}

fn ceil_char(s: &str, idx: usize) -> usize {
    (idx.min(s.len())..=s.len())
        .find(|&k| s.is_char_boundary(k))
        .unwrap_or(s.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::Currency;
    use crate::engine::research::compute_enterprise_value_usd;
    use crate::engine::test_fixtures::ymd;
    use crate::ids::AssetId;
    use crate::market_data::FxRates;

    fn fin(cash: Decimal, debt: Option<Decimal>, burn: Decimal, sh: Decimal) -> BiotechFinancials {
        let mut f = BiotechFinancials::empty(AssetId::new(), "USD");
        (
            f.cash_and_equivalents,
            f.total_debt,
            f.quarterly_operating_burn,
            f.shares_outstanding,
            f.period_end_date,
        ) = (
            Some(cash),
            debt,
            Some(burn),
            Some(sh),
            Some(ymd(2026, 9, 30)),
        );
        f
    }

    fn doc<'a>(
        plain_text: &'a str,
        d: NaiveDate,
        acc: &'a str,
        doc_role: &'a str,
    ) -> FilingTextContext<'a> {
        FilingTextContext {
            plain_text,
            filing_date: Some(d),
            form_type: Some("8-K"),
            accession_number: Some(acc),
            doc_role,
        }
    }

    #[test]
    fn detects_pepg_post_quarter_public_offering_and_dedups_pricing_vs_closing() {
        let f = fin(
            dec!(120_000_000),
            Some(dec!(0)),
            dec!(30_000_000),
            dec!(35_000_000),
        );
        let p = doc(
            "PepGen Inc. announced the pricing of an underwritten public offering of common stock for aggregate gross proceeds of approximately $125.0 million, before deducting underwriting discounts. PepGen has also granted the underwriters a 30-day option to purchase up to an additional 15% of the shares.",
            ymd(2026, 11, 12),
            "0001-26-000101",
            "ex99_1",
        );
        let c = doc(
            "PepGen Inc. announced the closing of its underwritten public offering, resulting in net proceeds of approximately $117.5 million after deducting underwriting discounts.",
            ymd(2026, 11, 14),
            "0001-26-000105",
            "ex99_1",
        );
        let s = compute_runway_with_pro_forma(&f, &[p, c], ymd(2026, 12, 15));
        assert!(
            s.cash_is_pro_forma
                && !s.cash_is_override
                && s.reported_cash == Some(dec!(120_000_000))
                && s.pro_forma_cash_delta == Some(dec!(117_500_000))
                && s.total_cash == Some(dec!(237_500_000))
        );
        assert!(
            s.post_quarter_financings.len() == 1
                && s.post_quarter_financings[0].kind == PublicOffering
                && s.post_quarter_financings[0].is_net_proceeds
                && s.tier == RunwayTier::Healthy
        );
    }

    #[test]
    fn detects_adrx_greenshoe_exercise_separately_from_base_offering() {
        let f = fin(dec!(180_000_000), None, dec!(25_000_000), dec!(50_000_000));
        let gs = doc(
            "On October 18, 2026, the underwriters exercised in full their option to purchase additional shares of common stock, resulting in additional gross proceeds of approximately $62.3 million.",
            ymd(2026, 10, 20),
            "0002-26-000201",
            "primary",
        );
        let s = compute_runway_with_pro_forma(&f, &[gs], ymd(2026, 11, 1));
        assert!(
            s.cash_is_pro_forma
                && s.pro_forma_cash_delta == Some(dec!(62_300_000))
                && s.total_cash == Some(dec!(242_300_000))
        );
        assert!(
            s.post_quarter_financings.len() == 1
                && s.post_quarter_financings[0].kind == GreenshoeExercise
        );
    }

    #[test]
    fn detects_avir_hercules_debt_draw_updating_both_cash_and_debt_preserving_ev() {
        let f = fin(
            dec!(100_000_000),
            Some(dec!(10_000_000)),
            dec!(20_000_000),
            dec!(80_000_000),
        );
        let h = doc(
            "Atea Pharmaceuticals entered into a Loan and Security Agreement with Hercules Capital providing for a term loan facility of up to $150.0 million, of which $65.0 million was funded at closing as Tranche 1.",
            ymd(2026, 10, 28),
            "0003-26-000301",
            "primary",
        );
        let s = compute_runway_with_pro_forma(&f, &[h], ymd(2026, 11, 1));
        assert!(
            s.cash_is_pro_forma
                && s.debt_is_pro_forma
                && s.post_quarter_financings[0].adds_debt
                && s.post_quarter_financings[0].label == "Hercules Capital Draw"
        );
        assert!(
            s.pro_forma_cash_delta == Some(dec!(65_000_000))
                && s.pro_forma_debt_delta == Some(dec!(65_000_000))
                && s.total_cash == Some(dec!(165_000_000))
                && s.total_debt == Some(dec!(75_000_000))
                && s.net_cash == Some(dec!(90_000_000))
        );
        assert_eq!(
            compute_enterprise_value_usd(
                Some(dec!(300_000_000)),
                Currency::Usd,
                s.total_cash,
                s.total_debt,
                Some("USD"),
                &FxRates::default()
            ),
            Some(dec!(210_000_000.00))
        );
    }

    #[test]
    fn detects_yarw_prefunded_warrants_and_adjusts_pro_forma_market_cap_and_ev() {
        let f = fin(
            dec!(150_000_000),
            Some(dec!(0)),
            dec!(15_000_000),
            dec!(11_500_000),
        );
        let d = doc(
            "Following the reverse merger, the company has 11.5 million shares of common stock outstanding and pre-funded warrants to purchase up to 23.7 million shares of common stock at an exercise price of $0.0001 per share.",
            ymd(2026, 10, 15),
            "0004-26-000401",
            "primary",
        );
        let s = compute_runway_with_pro_forma(&f, &[d], ymd(2026, 11, 1));
        assert!(
            s.pre_funded_warrant_shares == Some(dec!(23_700_000))
                && s.fully_diluted_shares == Some(dec!(35_200_000))
        );
        let (eff_mc, is_pf) =
            resolve_pro_forma_market_cap(Some(dec!(115_000_000)), Some(dec!(10.00)), Some(&s));
        assert!(eff_mc == Some(dec!(352_000_000.00)) && is_pf);
        assert_eq!(
            compute_enterprise_value_usd(
                eff_mc,
                Currency::Usd,
                s.total_cash,
                s.total_debt,
                Some("USD"),
                &FxRates::default()
            ),
            Some(dec!(202_000_000.00))
        );
        assert_eq!(
            resolve_pro_forma_market_cap(Some(dec!(350_000_000)), Some(dec!(10.00)), Some(&s)),
            (Some(dec!(350_000_000)), false)
        );
    }

    #[test]
    fn ignores_shelf_registrations_milestones_and_pre_quarter_offerings() {
        let f = fin(dec!(200_000_000), None, dec!(20_000_000), dec!(50_000_000));
        let sh = doc(
            "The company filed a shelf registration statement on Form S-3 under which it may offer and sell from time to time up to $300 million of common stock. Under the collaboration, the company is eligible to receive up to $500 million in future milestone payments and tiered royalties.",
            ymd(2026, 10, 10),
            "0005-26-000501",
            "primary",
        );
        let pre = doc(
            "Completed an underwritten public offering for aggregate gross proceeds of $100 million.",
            ymd(2026, 8, 15),
            "0005-26-000400",
            "ex99_1",
        );
        let s = compute_runway_with_pro_forma(&f, &[sh, pre], ymd(2026, 11, 1));
        assert!(
            !s.cash_is_pro_forma
                && s.post_quarter_financings.is_empty()
                && s.total_cash == Some(dec!(200_000_000))
        );
    }

    #[test]
    fn manual_override_cash_takes_precedence_while_still_surfacing_events() {
        let mut f = fin(dec!(100_000_000), None, dec!(20_000_000), dec!(40_000_000));
        f.override_cash = Some(dec!(250_000_000));
        let off = doc(
            "Closed its underwritten public offering for net proceeds of $115 million.",
            ymd(2026, 10, 20),
            "0006-26-000601",
            "ex99_1",
        );
        let s = compute_runway_with_pro_forma(&f, &[off], ymd(2026, 11, 1));
        assert!(
            s.cash_is_override
                && !s.cash_is_pro_forma
                && s.total_cash == Some(dec!(250_000_000))
                && s.post_quarter_financings.len() == 1
        );
    }

    #[test]
    fn handles_utf8_punctuation_non_usd_currency_in_quarter_recap_and_exercised_pfw() {
        let fu = fin(dec!(100_000_000), None, dec!(20_000_000), dec!(11_500_000));
        let u8 = doc(
            "Closed its underwritten public offering for net proceeds of $80 million—expected to fund operations—and issued pre-funded warrants to purchase 15 million—or 15,000,000—shares of common stock.",
            ymd(2026, 10, 20),
            "0007-26-000701",
            "ex99_1",
        );
        let us = compute_runway_with_pro_forma(&fu, &[u8], ymd(2026, 11, 1));
        assert!(
            us.pro_forma_cash_delta == Some(dec!(80_000_000))
                && us.pre_funded_warrant_shares == Some(dec!(15_000_000))
        );

        let mut fe = BiotechFinancials::empty(AssetId::new(), "EUR");
        (
            fe.cash_and_equivalents,
            fe.quarterly_operating_burn,
            fe.period_end_date,
        ) = (
            Some(dec!(200_000_000)),
            Some(dec!(20_000_000)),
            Some(ymd(2026, 9, 30)),
        );
        let es = compute_runway_with_pro_forma(&fe, &[u8], ymd(2026, 11, 1));
        assert!(
            !es.cash_is_pro_forma
                && es.total_cash == Some(dec!(200_000_000))
                && es.post_quarter_financings.len() == 1
        );

        let rec = doc(
            "During the third quarter of 2026, the company sold shares under its ATM offering for gross proceeds of $50 million.",
            ymd(2026, 11, 5),
            "0007-26-000702",
            "ex99_1",
        );
        let rs = compute_runway_with_pro_forma(&fu, &[rec], ymd(2026, 11, 10));
        assert!(!rs.cash_is_pro_forma && rs.post_quarter_financings.is_empty());

        let fx = fin(dec!(150_000_000), None, dec!(15_000_000), dec!(35_200_000));
        let ok = FilingTextContext {
            plain_text: "As of year end, there were 11.5 million shares of common stock outstanding and pre-funded warrants to purchase up to 23.7 million shares of common stock.",
            filing_date: Some(ymd(2026, 3, 15)),
            form_type: Some("10-K"),
            accession_number: Some("0007-26-000100"),
            doc_role: "business_summary",
        };
        let exs = compute_runway_with_pro_forma(&fx, &[ok], ymd(2026, 11, 1));
        assert!(exs.pre_funded_warrant_shares.is_none() && exs.fully_diluted_shares.is_none());
    }
}
