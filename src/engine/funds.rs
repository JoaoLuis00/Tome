//! Pure SEC Form 13F-HR specialist hedge fund amendment resolution, QoQ diffs, ownership, and consensus.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::domain::funds::{
    AmendmentType::*,
    ConsensusFundBrief, CusipTickerMapping, Fund13fFiling, Fund13fHolding, FundHoldingDiff,
    FundPositionAction::{self, *},
    FundQuarterSummary,
    PutCall::{self, *},
    SmartMoneyConsensusRow, TickerFundOwnershipRow, TickerFundOwnershipSummary, TrackedFund,
};
use crate::engine::math::{checked_pct_dp, pick};
use crate::ids::{AssetId, TrackedFundId};

const Z: Decimal = Decimal::ZERO;

pub fn resolve_effective_quarter_holdings(
    filings: &[(&Fund13fFiling, &[Fund13fHolding])],
) -> Option<(NaiveDate, Vec<Fund13fHolding>)> {
    if filings.is_empty() {
        return None;
    }
    let mut ord = filings.to_vec();
    ord.sort_by(|(a, _), (b, _)| {
        a.filing_date
            .cmp(&b.filing_date)
            .then_with(|| a.is_amendment.cmp(&b.is_amendment))
            .then_with(|| a.accession_number.cmp(&b.accession_number))
    });
    let (mut latest, mut map): (_, BTreeMap<(String, PutCall), Fund13fHolding>) =
        (ord[0].0.filing_date, BTreeMap::new());
    for (f, hs) in ord {
        latest = latest.max(f.filing_date);
        if f.is_amendment && hs.is_empty() && !map.is_empty() {
            continue;
        }
        let merge = f.is_amendment && f.amendment_type == Some(NewHoldings);
        if !merge {
            map.clear();
        }
        for h in hs {
            let k = (h.cusip.clone(), h.put_call);
            if merge {
                map.entry(k)
                    .and_modify(|e| {
                        e.shares += h.shares;
                        e.value_usd += h.value_usd;
                        if e.asset_id.is_none() {
                            e.asset_id = h.asset_id;
                        }
                    })
                    .or_insert_with(|| h.clone());
            } else {
                map.insert(k, h.clone());
            }
        }
    }
    Some((latest, map.into_values().collect()))
}

fn agg_holdings(hs: &[Fund13fHolding]) -> BTreeMap<(String, PutCall), Fund13fHolding> {
    let mut map: BTreeMap<(String, PutCall), Fund13fHolding> = BTreeMap::new();
    for h in hs {
        map.entry((h.cusip.clone(), h.put_call))
            .and_modify(|e| {
                e.shares += h.shares;
                e.value_usd += h.value_usd;
                if e.issuer_name.is_empty() && !h.issuer_name.is_empty() {
                    e.issuer_name = h.issuer_name.clone();
                }
                if e.title_of_class.is_empty() && !h.title_of_class.is_empty() {
                    e.title_of_class = h.title_of_class.clone();
                }
                if e.asset_id.is_none() {
                    e.asset_id = h.asset_id;
                }
            })
            .or_insert_with(|| h.clone());
    }
    map
}

fn act_kind(
    has_p: bool,
    c_act: bool,
    p_act: bool,
    sh: Decimal,
    psh: Decimal,
    val: Decimal,
    pval: Decimal,
) -> FundPositionAction {
    if !has_p {
        Unchanged
    } else if !p_act && c_act {
        New
    } else if p_act && !c_act {
        Exited
    } else if sh > psh {
        Added
    } else if sh < psh {
        Trimmed
    } else if sh.is_zero() && c_act && p_act {
        if val > pval {
            Added
        } else if val < pval {
            Trimmed
        } else {
            Unchanged
        }
    } else {
        Unchanged
    }
}

pub fn compute_fund_quarter_diff(
    period_of_report: NaiveDate,
    filing_date: NaiveDate,
    current_holdings: &[Fund13fHolding],
    prior_period_of_report: Option<NaiveDate>,
    prior_holdings: Option<&[Fund13fHolding]>,
    cusip_map: &HashMap<String, CusipTickerMapping>,
    ticker_to_asset: &HashMap<String, AssetId>,
) -> FundQuarterSummary {
    let (cm, pm) = (
        agg_holdings(current_holdings),
        prior_holdings.map(agg_holdings).unwrap_or_default(),
    );
    let (tv, ptv, has_p): (Decimal, _, _) = (
        cm.values().map(|h| h.value_usd).sum(),
        prior_holdings.map(|_| pm.values().map(|h| h.value_usd).sum()),
        prior_holdings.is_some(),
    );
    let keys: Vec<_> = cm
        .keys()
        .chain(pm.keys().filter(|k| !cm.contains_key(*k)))
        .cloned()
        .collect();
    let (mut diffs, mut cnt) = (Vec::with_capacity(keys.len()), [0usize; 5]);

    for key in keys {
        let (c, p, (cu, pc)) = (cm.get(&key), pm.get(&key), key);
        let issuer_name = c.or(p).map(|h| h.issuer_name.clone()).unwrap_or_default();
        let title_of_class = c
            .or(p)
            .map(|h| h.title_of_class.clone())
            .unwrap_or_default();
        let mp = cusip_map.get(&cu);
        let (ticker, exchange) = (
            mp.and_then(|m| m.ticker.clone()),
            mp.and_then(|m| m.exchange.clone()),
        );
        let asset_id = if mp.is_some() {
            ticker
                .as_ref()
                .and_then(|t| ticker_to_asset.get(&t.trim().to_ascii_uppercase()).copied())
        } else {
            c.and_then(|h| h.asset_id)
                .or_else(|| p.and_then(|h| h.asset_id))
        };
        let (sh, psh, val, pval) = (
            c.map_or(Z, |h| h.shares),
            p.map_or(Z, |h| h.shares),
            c.map_or(Z, |h| h.value_usd),
            p.map_or(Z, |h| h.value_usd),
        );
        let action = act_kind(
            has_p,
            c.is_some() && (sh > Z || val > Z),
            p.is_some() && (psh > Z || pval > Z),
            sh,
            psh,
            val,
            pval,
        );
        cnt[match action {
            New => 0,
            Added => 1,
            Unchanged => 2,
            Trimmed => 3,
            Exited => 4,
        }] += 1;
        let sd_pct = (has_p && psh > Z)
            .then(|| checked_pct_dp(sh - psh, psh, 2))
            .flatten();
        let pw = pick(val > Z, checked_pct_dp(val, tv, 4).unwrap_or(Z), Z);
        diffs.push(FundHoldingDiff {
            cusip: cu,
            put_call: pc,
            issuer_name,
            title_of_class,
            ticker,
            exchange,
            asset_id,
            shares: sh,
            prior_shares: psh,
            share_delta: sh - psh,
            share_delta_pct: sd_pct,
            value_usd: val,
            prior_value_usd: pval,
            value_delta_usd: val - pval,
            portfolio_weight_pct: pw,
            action,
        });
    }
    diffs.sort_by(|a, b| {
        (a.action == Exited)
            .cmp(&(b.action == Exited))
            .then_with(|| b.value_usd.cmp(&a.value_usd))
            .then_with(|| b.prior_value_usd.cmp(&a.prior_value_usd))
            .then_with(|| a.cusip.cmp(&b.cusip))
    });
    FundQuarterSummary {
        period_of_report,
        filing_date,
        prior_period_of_report,
        total_value_usd: tv,
        prior_total_value_usd: ptv,
        total_positions: cnt[..4].iter().sum(),
        new_count: cnt[0],
        added_count: cnt[1],
        unchanged_count: cnt[2],
        trimmed_count: cnt[3],
        exited_count: cnt[4],
        holdings: diffs,
    }
}

pub struct FundLatestQuarter<'a> {
    pub fund: &'a TrackedFund,
    pub summary: &'a FundQuarterSummary,
}

pub fn compute_ticker_fund_ownership(
    asset_id: AssetId,
    ticker: &str,
    shares_outstanding: Option<Decimal>,
    fund_quarters: &[FundLatestQuarter<'_>],
) -> TickerFundOwnershipSummary {
    let (tu, vso) = (
        ticker.trim().to_ascii_uppercase(),
        shares_outstanding.filter(|&s| s > Z),
    );
    let (mut rows, mut hl, mut an, mut te, mut tsh, mut tv) =
        (Vec::new(), 0usize, 0usize, 0usize, Z, Z);

    for fq in fund_quarters.iter().filter(|fq| fq.fund.enabled) {
        let (mut heq, mut aeq, mut teq) = (false, false, false);
        for h in &fq.summary.holdings {
            let ok = h.asset_id.map_or_else(
                || {
                    !tu.is_empty()
                        && h.ticker
                            .as_deref()
                            .is_some_and(|t| t.trim().eq_ignore_ascii_case(&tu))
                },
                |aid| aid == asset_id,
            );
            if !ok {
                continue;
            }
            if h.put_call == Equity {
                if h.action != Exited && h.shares > Z {
                    (heq, tsh, tv) = (true, tsh + h.shares, tv + h.value_usd);
                }
                match h.action {
                    New | Added => aeq = true,
                    Trimmed | Exited => teq = true,
                    Unchanged => {}
                }
            }
            let pso = (h.put_call == Equity && h.shares > Z)
                .then(|| vso.and_then(|so| checked_pct_dp(h.shares, so, 2)))
                .flatten();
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
                pct_of_shares_outstanding: pso,
                share_delta: h.share_delta,
                share_delta_pct: h.share_delta_pct,
                action: h.action,
            });
        }
        (hl, an, te) = (
            hl + usize::from(heq),
            an + usize::from(aeq),
            te + usize::from(teq),
        );
    }
    rows.sort_by(|a, b| {
        (a.action == Exited)
            .cmp(&(b.action == Exited))
            .then_with(|| a.put_call.cmp(&b.put_call))
            .then_with(|| b.value_usd.cmp(&a.value_usd))
            .then_with(|| a.fund_short_name.cmp(&b.fund_short_name))
    });
    let tot_pso = (tsh > Z)
        .then(|| vso.and_then(|so| checked_pct_dp(tsh, so, 2)))
        .flatten();
    TickerFundOwnershipSummary {
        holders_count: hl,
        added_or_new_count: an,
        trimmed_or_exited_count: te,
        total_tracked_shares: tsh,
        total_tracked_value_usd: tv,
        total_pct_of_shares_outstanding: tot_pso,
        ipo_status: None,
        rows,
    }
}

pub fn compute_smart_money_consensus(
    fund_quarters: &[FundLatestQuarter<'_>],
    equity_only: bool,
) -> Vec<SmartMoneyConsensusRow> {
    struct FA {
        fid: TrackedFundId,
        sn: String,
        hp: bool,
        sh: Decimal,
        psh: Decimal,
        val: Decimal,
        pval: Decimal,
        pw: Decimal,
    }
    struct Acc {
        cu: String,
        tk: Option<String>,
        iss: String,
        aid: Option<AssetId>,
        tsh: Decimal,
        tv: Decimal,
        ndv: Decimal,
        fs: HashMap<TrackedFundId, FA>,
    }

    let mut groups: HashMap<String, Acc> = HashMap::new();
    for fq in fund_quarters.iter().filter(|fq| fq.fund.enabled) {
        let hp = fq.summary.prior_period_of_report.is_some();
        for h in fq
            .summary
            .holdings
            .iter()
            .filter(|h| h.put_call != Put && (!equity_only || h.put_call == Equity))
        {
            let key = h
                .ticker
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map_or_else(
                    || format!("C:{}", h.cusip),
                    |t| format!("T:{}", t.to_ascii_uppercase()),
                );
            let acc = groups.entry(key).or_insert_with(|| Acc {
                cu: h.cusip.clone(),
                tk: h.ticker.clone(),
                iss: h.issuer_name.clone(),
                aid: h.asset_id,
                tsh: Z,
                tv: Z,
                ndv: Z,
                fs: HashMap::new(),
            });
            acc.aid = acc.aid.or(h.asset_id);
            if acc.tk.is_none() {
                acc.tk = h.ticker.clone();
            }
            (acc.tsh, acc.tv, acc.ndv) = (
                acc.tsh + h.shares,
                acc.tv + h.value_usd,
                acc.ndv + h.value_delta_usd,
            );
            acc.fs
                .entry(fq.fund.id)
                .and_modify(|fa| {
                    (fa.sh, fa.psh, fa.val, fa.pval, fa.pw) = (
                        fa.sh + h.shares,
                        fa.psh + h.prior_shares,
                        fa.val + h.value_usd,
                        fa.pval + h.prior_value_usd,
                        fa.pw + h.portfolio_weight_pct,
                    );
                })
                .or_insert_with(|| FA {
                    fid: fq.fund.id,
                    sn: fq.fund.short_name.clone(),
                    hp,
                    sh: h.shares,
                    psh: h.prior_shares,
                    val: h.value_usd,
                    pval: h.prior_value_usd,
                    pw: h.portfolio_weight_pct,
                });
        }
    }

    let mut rows: Vec<_> = groups
        .into_values()
        .map(|acc| {
            let (mut hl, mut cnt) = (0usize, [0usize; 4]);
            let mut funds: Vec<_> = acc
                .fs
                .into_values()
                .map(|fa| {
                    let (ca, pa) = (fa.sh > Z || fa.val > Z, fa.psh > Z || fa.pval > Z);
                    let act = act_kind(fa.hp, ca, pa, fa.sh, fa.psh, fa.val, fa.pval);
                    if ca && act != Exited {
                        hl += 1;
                    }
                    match act {
                        New => cnt[0] += 1,
                        Added => cnt[1] += 1,
                        Trimmed => cnt[2] += 1,
                        Exited => cnt[3] += 1,
                        Unchanged => {}
                    }
                    let sdp = (fa.hp && fa.psh > Z)
                        .then(|| checked_pct_dp(fa.sh - fa.psh, fa.psh, 2))
                        .flatten();
                    ConsensusFundBrief {
                        fund_id: fa.fid,
                        short_name: fa.sn,
                        action: act,
                        value_usd: fa.val,
                        portfolio_weight_pct: fa.pw,
                        share_delta_pct: sdp,
                    }
                })
                .collect();
            funds.sort_by(|a, b| {
                b.value_usd
                    .cmp(&a.value_usd)
                    .then_with(|| a.short_name.cmp(&b.short_name))
            });
            SmartMoneyConsensusRow {
                cusip: acc.cu,
                ticker: acc.tk,
                issuer_name: acc.iss,
                asset_id: acc.aid,
                holders_count: hl,
                new_count: cnt[0],
                added_count: cnt[1],
                trimmed_count: cnt[2],
                exited_count: cnt[3],
                total_shares: acc.tsh,
                total_value_usd: acc.tv,
                net_value_delta_usd: acc.ndv,
                ipo_status: None,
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

pub fn compute_asset_fund_counts(
    assets: &[(AssetId, String)],
    fund_quarters: &[FundLatestQuarter<'_>],
) -> HashMap<AssetId, (usize, usize)> {
    let (mut by_id, mut by_tk): (HashMap<_, Vec<_>>, HashMap<_, Vec<_>>) =
        (HashMap::new(), HashMap::new());
    for (id, t) in assets {
        by_id.entry(*id).or_default().push(*id);
        by_tk
            .entry(t.trim().to_ascii_uppercase())
            .or_default()
            .push(*id);
    }
    let (mut counts, empty): (HashMap<AssetId, (usize, usize)>, _) = (HashMap::new(), Vec::new());
    for fq in fund_quarters.iter().filter(|fq| fq.fund.enabled) {
        let (mut held, mut add) = (HashSet::new(), HashSet::new());
        for h in fq.summary.holdings.iter().filter(|h| h.put_call == Equity) {
            let ids = match h.asset_id {
                Some(aid) => by_id.get(&aid).unwrap_or(&empty),
                None => h
                    .ticker
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .and_then(|t| by_tk.get(&t.to_ascii_uppercase()))
                    .unwrap_or(&empty),
            };
            for &aid in ids {
                if h.action != Exited && h.shares > Z {
                    held.insert(aid);
                }
                if matches!(h.action, New | Added) {
                    add.insert(aid);
                }
            }
        }
        for aid in held {
            counts.entry(aid).or_insert((0, 0)).0 += 1;
        }
        for aid in add {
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
    use crate::engine::test_fixtures::{tracked_fund, ymd};
    use crate::ids::FundFilingId;

    fn sf(sh: &str, cik: &str) -> TrackedFund {
        TrackedFund {
            cik: cik.into(),
            name: format!("{sh} Advisors LP"),
            short_name: sh.into(),
            ..tracked_fund(sh, FundCategory::BiotechSpecialist)
        }
    }

    fn fl(
        fid: TrackedFundId,
        acc: &str,
        pr_fd: (NaiveDate, NaiveDate),
        at: Option<crate::domain::funds::AmendmentType>,
        v: i64,
    ) -> Fund13fFiling {
        Fund13fFiling {
            id: FundFilingId::new(),
            fund_id: fid,
            accession_number: acc.into(),
            period_of_report: pr_fd.0,
            filing_date: pr_fd.1,
            is_amendment: at.is_some(),
            amendment_type: at,
            total_value_usd: Decimal::from(v),
            synced_at: Utc::now(),
        }
    }

    fn cr(c: &str, t: Option<&str>, nm: Option<&str>, src: &str) -> CusipTickerMapping {
        CusipTickerMapping {
            cusip: c.into(),
            ticker: t.map(Into::into),
            exchange: t.map(|_| "US".into()),
            figi: None,
            name: nm.map(Into::into),
            source: src.into(),
            updated_at: Utc::now(),
        }
    }

    fn hd(
        fid: FundFilingId,
        c_pc: (&str, PutCall),
        iss: &str,
        sv: (i64, i64),
        aid: Option<AssetId>,
    ) -> Fund13fHolding {
        Fund13fHolding {
            filing_id: fid,
            cusip: c_pc.0.into(),
            put_call: c_pc.1,
            issuer_name: iss.into(),
            title_of_class: "COM".into(),
            shares: Decimal::from(sv.0),
            value_usd: Decimal::from(sv.1),
            asset_id: aid,
        }
    }

    #[test]
    fn resolves_restatement_and_new_holdings_amendments() {
        let (fid, p) = (TrackedFundId::new(), ymd(2025, 12, 31));
        let base = fl(fid, "0001-26-000001", (p, ymd(2026, 2, 14)), None, 100);
        let add = fl(
            fid,
            "0001-26-000002",
            (p, ymd(2026, 2, 20)),
            Some(NewHoldings),
            50,
        );
        let rst = fl(
            fid,
            "0001-26-000003",
            (p, ymd(2026, 3, 1)),
            Some(Restatement),
            200,
        );
        let hb = vec![hd(
            base.id,
            ("92686J106", Equity),
            "VIKING",
            (1000, 100),
            None,
        )];
        let ha = vec![hd(
            add.id,
            ("60770K107", Equity),
            "MODERNA",
            (500, 50),
            None,
        )];
        let hr = vec![hd(
            rst.id,
            ("92686J106", Equity),
            "VIKING",
            (2000, 200),
            None,
        )];
        let (d1, m) = resolve_effective_quarter_holdings(&[(&add, &ha), (&base, &hb)]).unwrap();
        let (d2, r) =
            resolve_effective_quarter_holdings(&[(&rst, &hr), (&add, &ha), (&base, &hb)]).unwrap();
        assert!(
            d1 == add.filing_date
                && m.len() == 2
                && d2 == rst.filing_date
                && r.len() == 1
                && r[0].shares == dec!(2000)
        );
    }

    #[test]
    fn computes_qoq_diff_ownership_and_consensus() {
        let (vid, fq3, fq4, f2q4) = (
            AssetId::new(),
            FundFilingId::new(),
            FundFilingId::new(),
            FundFilingId::new(),
        );
        let cmap = HashMap::from([(
            "92686J106".into(),
            cr(
                "92686J106",
                Some("VKTX"),
                Some("VIKING THERAPEUTICS"),
                "openfigi",
            ),
        )]);
        let t2a = HashMap::from([("VKTX".into(), vid)]);
        let q3 = vec![
            hd(fq3, ("92686J106", Equity), "VIKING", (1000, 50000), None),
            hd(fq3, ("111111111", Equity), "TRIMMED CO", (500, 25000), None),
            hd(fq3, ("222222222", Equity), "EXITED CO", (300, 15000), None),
            hd(fq3, ("333333333", Equity), "FLAT CO", (100, 10000), None),
        ];
        let q4 = vec![
            hd(fq4, ("92686J106", Equity), "VIKING", (1500, 90000), None),
            hd(fq4, ("111111111", Equity), "TRIMMED CO", (250, 10000), None),
            hd(fq4, ("333333333", Equity), "FLAT CO", (100, 10000), None),
            hd(fq4, ("444444444", Equity), "NEW CO", (800, 40000), None),
            hd(fq4, ("92686J106", Call), "VIKING", (200, 5000), None),
        ];
        let (q4d, fd, q3d) = (ymd(2025, 12, 31), ymd(2026, 2, 14), ymd(2025, 9, 30));
        let d1 = compute_fund_quarter_diff(q4d, fd, &q4, Some(q3d), Some(&q3), &cmap, &t2a);
        assert!(
            (
                d1.new_count,
                d1.added_count,
                d1.trimmed_count,
                d1.unchanged_count,
                d1.exited_count
            ) == (2, 1, 1, 1, 1)
        );
        let v = d1
            .holdings
            .iter()
            .find(|h| h.cusip == "92686J106" && h.put_call == Equity)
            .unwrap();
        assert!(
            v.action == Added
                && v.share_delta == dec!(500)
                && v.share_delta_pct == Some(dec!(50.00))
                && v.asset_id == Some(vid)
        );

        let (f1, f2) = (
            sf("Baker Bros", "0001263508"),
            sf("RA Capital", "0001346824"),
        );
        let d2 = compute_fund_quarter_diff(
            q4d,
            fd,
            &[hd(
                f2q4,
                ("92686J106", Equity),
                "VIKING",
                (500, 30000),
                Some(vid),
            )],
            Some(q3d),
            Some(&[]),
            &cmap,
            &t2a,
        );
        let qs = vec![
            FundLatestQuarter {
                fund: &f1,
                summary: &d1,
            },
            FundLatestQuarter {
                fund: &f2,
                summary: &d2,
            },
        ];
        let own = compute_ticker_fund_ownership(vid, "VKTX", Some(dec!(10000)), &qs);
        assert!(
            (
                own.holders_count,
                own.added_or_new_count,
                own.total_tracked_shares,
                own.total_pct_of_shares_outstanding,
                own.rows.len()
            ) == (2, 2, dec!(2000), Some(dec!(20.00)), 3)
        );
        let cons = compute_smart_money_consensus(&qs, true);
        assert!(
            (
                cons[0].ticker.as_deref(),
                cons[0].holders_count,
                cons[0].new_count,
                cons[0].added_count
            ) == (Some("VKTX"), 2, 1, 1)
        );
        assert_eq!(
            compute_asset_fund_counts(&[(vid, "VKTX".into())], &qs).get(&vid),
            Some(&(2, 2))
        );
    }

    #[test]
    fn empty_amendment_does_not_wipe_base_and_consensus_handles_cusip_change_and_puts() {
        let (fnd, p) = (sf("Baker Bros", "0001263508"), ymd(2025, 12, 31));
        let base = fl(
            fnd.id,
            "0001-26-000001",
            (p, ymd(2026, 2, 14)),
            None,
            100_000,
        );
        let empty = fl(
            fnd.id,
            "0001-26-000002",
            (p, ymd(2026, 2, 20)),
            Some(Restatement),
            0,
        );
        let br = vec![hd(
            base.id,
            ("92686J106", Equity),
            "VIKING",
            (1000, 100_000),
            None,
        )];
        let (_, eff) = resolve_effective_quarter_holdings(&[(&base, &br), (&empty, &[])]).unwrap();
        assert!(eff.len() == 1 && eff[0].shares == dec!(1000));

        let cmap = HashMap::from([
            (
                "111111111".into(),
                cr("111111111", Some("VKTX"), Some("VIKING"), "manual"),
            ),
            (
                "222222222".into(),
                cr("222222222", Some("VKTX"), Some("VIKING"), "manual"),
            ),
            (
                "333333333".into(),
                cr("333333333", Some("PUTONLY"), Some("PUT ONLY CO"), "manual"),
            ),
            ("444444444".into(), cr("444444444", None, None, "manual")),
        ]);
        let q3 = vec![hd(
            base.id,
            ("111111111", Equity),
            "VIKING OLD",
            (1000, 50_000),
            None,
        )];
        let q4 = vec![
            hd(
                base.id,
                ("222222222", Equity),
                "VIKING NEW",
                (1500, 90_000),
                None,
            ),
            hd(
                base.id,
                ("333333333", Put),
                "PUT ONLY CO",
                (500, 20_000),
                None,
            ),
            hd(
                base.id,
                ("444444444", Equity),
                "CLEARED CO",
                (100, 5_000),
                Some(AssetId::new()),
            ),
        ];
        let sum = compute_fund_quarter_diff(
            p,
            base.filing_date,
            &q4,
            Some(ymd(2025, 9, 30)),
            Some(&q3),
            &cmap,
            &HashMap::new(),
        );
        assert!(
            sum.holdings
                .iter()
                .find(|h| h.cusip == "444444444")
                .unwrap()
                .asset_id
                .is_none()
        );
        let cons = compute_smart_money_consensus(
            &[FundLatestQuarter {
                fund: &fnd,
                summary: &sum,
            }],
            false,
        );
        assert!(cons.iter().all(|r| r.ticker.as_deref() != Some("PUTONLY")));
        let v = cons
            .iter()
            .find(|r| r.ticker.as_deref() == Some("VKTX"))
            .unwrap();
        assert!(
            (
                v.holders_count,
                v.added_count,
                v.exited_count,
                v.funds[0].action,
                v.funds[0].share_delta_pct
            ) == (1, 1, 0, Added, Some(dec!(50.00)))
        );
    }

    #[test]
    fn multi_exchange_asset_matching_is_consistent_across_ownership_and_matrix() {
        let (uid, eid, fnd) = (
            AssetId::new(),
            AssetId::new(),
            sf("Baker Bros", "0001263508"),
        );
        let cmap = HashMap::from([(
            "92686J106".into(),
            CusipTickerMapping {
                exchange: Some("NASDAQ".into()),
                ..cr("92686J106", Some("VKTX"), None, "manual")
            },
        )]);
        let sum = compute_fund_quarter_diff(
            ymd(2025, 12, 31),
            ymd(2026, 2, 14),
            &[hd(
                FundFilingId::new(),
                ("92686J106", Equity),
                "VIKING",
                (1000, 50_000),
                Some(uid),
            )],
            None,
            None,
            &cmap,
            &HashMap::from([("VKTX".into(), uid)]),
        );
        let fq = [FundLatestQuarter {
            fund: &fnd,
            summary: &sum,
        }];
        assert_eq!(
            (
                compute_ticker_fund_ownership(uid, "VKTX", None, &fq).holders_count,
                compute_ticker_fund_ownership(eid, "VKTX", None, &fq).holders_count
            ),
            (1, 0)
        );
        let cnts = compute_asset_fund_counts(&[(uid, "VKTX".into()), (eid, "VKTX".into())], &fq);
        assert_eq!((cnts.get(&uid), cnts.get(&eid)), (Some(&(1, 0)), None));
    }
}
