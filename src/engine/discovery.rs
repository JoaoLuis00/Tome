//! Opportunity Discovery Radar: 13F clusters, 13D/G stakes, CT.gov inflections, PDUFA dates, and dislocations.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::domain::discovery::{DiscoveryFeedKind::*, TrialInflectionKind::*, *};
use crate::domain::funds::{FundCategory, FundPositionAction as FPA};
use crate::domain::research::{ClinicalTrialSearchHit, IpoStatus, RunwayStatus, RunwaySummary};
use crate::domain::scorecard::ScorecardCompactSummary;
use crate::engine::funds::{FundLatestQuarter, compute_smart_money_consensus};
use crate::engine::math::{has_pipe, pick};
use crate::ids::AssetId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvictionClusterCandidate {
    pub ticker: Option<String>,
    pub name: String,
    pub asset_id: Option<AssetId>,
    pub detail: ConvictionClusterDetail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DislocationCandidate {
    pub asset_id: AssetId,
    pub ticker: String,
    pub name: String,
    pub detail: DislocationDetail,
}

pub fn detect_conviction_clusters(
    latest_quarters: &[FundLatestQuarter<'_>],
    held_ids: &HashSet<AssetId>,
    held_tk: &HashSet<String>,
) -> Vec<ConvictionClusterCandidate> {
    detect_conviction_clusters_with_ipo(latest_quarters, held_ids, held_tk, &HashMap::new())
}

pub fn detect_conviction_clusters_with_ipo(
    latest_quarters: &[FundLatestQuarter<'_>],
    held_ids: &HashSet<AssetId>,
    held_tk: &HashSet<String>,
    ipo_by_key: &HashMap<String, IpoStatus>,
) -> Vec<ConvictionClusterCandidate> {
    let spec: Vec<_> = latest_quarters
        .iter()
        .filter(|fq| fq.fund.enabled && fq.fund.category == FundCategory::BiotechSpecialist)
        .map(|fq| FundLatestQuarter {
            fund: fq.fund,
            summary: fq.summary,
        })
        .collect();
    if spec.is_empty() {
        return Vec::new();
    }

    compute_smart_money_consensus(&spec, false)
        .into_iter()
        .filter_map(|row| {
            if row.holders_count == 0 || row.asset_id.is_some_and(|id| held_ids.contains(&id)) {
                return None;
            }
            let norm_t = row
                .ticker
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_ascii_uppercase);
            if norm_t.as_ref().is_some_and(|t| held_tk.contains(t)) {
                return None;
            }
            let ipo_status = norm_t
                .as_deref()
                .and_then(|t| ipo_by_key.get(t))
                .or_else(|| ipo_by_key.get(&row.cusip.to_ascii_uppercase()))
                .cloned();
            let debut = ipo_status.as_ref().is_some_and(|s| s.is_ipo_debut_quarter);
            let (mut new_add, mut hi_conv, mut max_wt) = (0usize, 0usize, Decimal::ZERO);
            for fb in row.funds.iter().filter(|f| f.action != FPA::Exited) {
                max_wt = max_wt.max(fb.portfolio_weight_pct);
                if (!debut && fb.action == FPA::New)
                    || (fb.action == FPA::Added
                        && fb.share_delta_pct.is_some_and(|p| p >= dec!(25)))
                {
                    new_add += 1;
                }
                if fb.portfolio_weight_pct >= dec!(2) {
                    hi_conv += 1;
                }
            }
            (new_add >= 2 || hi_conv >= 1).then_some(ConvictionClusterCandidate {
                ticker: row.ticker,
                name: row.issuer_name,
                asset_id: row.asset_id,
                detail: ConvictionClusterDetail {
                    cusip: row.cusip,
                    specialist_holders_count: row.holders_count,
                    new_or_big_add_count: new_add,
                    high_conviction_count: hi_conv,
                    max_fund_weight_pct: max_wt,
                    total_specialist_value_usd: row.total_value_usd,
                    ipo_status,
                    funds: row.funds,
                },
            })
        })
        .collect()
}

pub fn filter_recent_13dg_filings(
    filings: &[Discovery13dgFiling],
    today: NaiveDate,
) -> Vec<Discovery13dgFiling> {
    let cutoff = today - Duration::days(90);
    let mut rec: Vec<_> = filings
        .iter()
        .filter(|f| f.filing_date >= cutoff && f.ownership_pct.is_none_or(|p| p >= dec!(5)))
        .cloned()
        .collect();
    rec.sort_by(|a, b| {
        b.filing_date
            .cmp(&a.filing_date)
            .then_with(|| a.accession_number.cmp(&b.accession_number))
    });
    rec
}

pub fn classify_trial_inflection(
    hit: &ClinicalTrialSearchHit,
    today: NaiveDate,
) -> Option<TrialInflectionKind> {
    if !matches!(
        hit.overall_status.trim().to_ascii_uppercase().as_str(),
        "RECRUITING" | "ACTIVE_NOT_RECRUITING" | "NOT_YET_RECRUITING"
    ) {
        return None;
    }
    let pu = hit.phase.trim().to_ascii_uppercase();
    if !has_pipe(&pu, "PHASE2|PHASE3|PHASE 2|PHASE 3") {
        return None;
    }
    if let Some(pcd) = hit
        .primary_completion_date
        .filter(|&d| d >= today && d <= today + Duration::days(365))
    {
        return Some(pick(
            pcd <= today + Duration::days(90),
            ImminentReadout0To90d,
            PivotalWindow3To12m,
        ));
    }
    let proto = hit.protocol.as_ref()?;
    let rand = proto.allocation.as_deref().is_some_and(|a| {
        let up = a.to_ascii_uppercase();
        up.contains("RANDOMIZED") && !has_pipe(&up, "NON_RANDOMIZED|NON-RANDOMIZED")
    });
    let recent = proto
        .start_date
        .is_some_and(|sd| sd >= today - Duration::days(180) && sd <= today + Duration::days(30));
    let p2b_3 = has_pipe(&pu, "PHASE3|PHASE 3")
        || hit.brief_title.to_ascii_lowercase().contains("phase 2b")
        || hit.enrollment.unwrap_or(0) >= 60;
    (rand && recent && p2b_3).then_some(NewRandomizedP2b3)
}

pub fn trial_hit_to_inflection(
    hit: &ClinicalTrialSearchHit,
    ticker: Option<String>,
    today: NaiveDate,
    fetched_at: DateTime<Utc>,
) -> Option<DiscoveryTrialInflection> {
    Some(DiscoveryTrialInflection {
        nct_id: hit.nct_id.clone(),
        brief_title: hit.brief_title.clone(),
        sponsor_name: hit.sponsor.clone(),
        ticker,
        phase: hit.phase.clone(),
        overall_status: hit.overall_status.clone(),
        inflection_kind: classify_trial_inflection(hit, today)?,
        conditions: hit.conditions.clone(),
        interventions: hit.interventions.clone(),
        enrollment: hit.enrollment,
        start_date: hit.protocol.as_ref().and_then(|p| p.start_date),
        primary_completion_date: hit.primary_completion_date,
        allocation: hit.protocol.as_ref().and_then(|p| p.allocation.clone()),
        fetched_at,
    })
}

pub fn filter_trial_inflections(
    rows: &[DiscoveryTrialInflection],
    today: NaiveDate,
) -> Vec<DiscoveryTrialInflection> {
    let (r_start, imm_grace) = (today - Duration::days(210), today - Duration::days(7));
    let (imm_end, win_end) = (today + Duration::days(90), today + Duration::days(370));
    rows.iter()
        .filter_map(|row| {
            let keep = match row.inflection_kind {
                ImminentReadout0To90d => row
                    .primary_completion_date
                    .is_some_and(|d| d >= imm_grace && d <= win_end),
                PivotalWindow3To12m => row
                    .primary_completion_date
                    .is_some_and(|d| d >= today && d <= win_end),
                NewRandomizedP2b3 => row.start_date.is_none_or(|d| d >= r_start),
            };
            if !keep {
                return None;
            }
            let mut c = row.clone();
            if c.inflection_kind == PivotalWindow3To12m
                && c.primary_completion_date
                    .is_some_and(|d| d >= today && d <= imm_end)
            {
                c.inflection_kind = ImminentReadout0To90d;
            }
            Some(c)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_specialist_dislocation(
    daily_prices: &BTreeMap<NaiveDate, Decimal>,
    latest_px: Option<Decimal>,
    runway: Option<&RunwaySummary>,
    distress_none: bool,
    holders: usize,
    max_wt: Decimal,
    today: NaiveDate,
) -> Option<DislocationDetail> {
    if holders == 0 || !distress_none {
        return None;
    }
    let r = runway?;
    let cf_pos = r.status == RunwayStatus::CashFlowPositive;
    if !cf_pos && r.runway_months.is_none_or(|m| m < dec!(12)) {
        return None;
    }
    let tgt90 = today - Duration::days(90);
    let p90 = daily_prices
        .range(today - Duration::days(110)..=today - Duration::days(70))
        .filter(|&(_, p)| *p > Decimal::ZERO)
        .min_by_key(|(d, _)| (**d - tgt90).num_days().abs())
        .map(|(_, p)| *p)?;
    let latest = latest_px.filter(|&p| p > Decimal::ZERO).or_else(|| {
        daily_prices
            .range(today - Duration::days(14)..=today)
            .rev()
            .map(|(_, p)| *p)
            .find(|&p| p > Decimal::ZERO)
    })?;
    let ret90 = ((latest - p90) / p90 * dec!(100)).round_dp(2);
    if !(-dec!(50)..=-dec!(25)).contains(&ret90) {
        return None;
    }
    let dd90 = daily_prices
        .range(today - Duration::days(95)..=today)
        .map(|(_, p)| *p)
        .chain(std::iter::once(latest))
        .filter(|&p| p > Decimal::ZERO)
        .max()
        .map(|pk| ((latest - pk) / pk * dec!(100)).round_dp(2));
    Some(DislocationDetail {
        return_90d_pct: ret90,
        drawdown_from_90d_high_pct: dd90,
        latest_price: latest,
        price_90d_ago: p90,
        runway_months: r.runway_months,
        is_cash_flow_positive: cf_pos,
        specialist_holders_count: holders,
        max_fund_weight_pct: max_wt,
        forensics_distress: "none".into(),
    })
}

pub struct DiscoveryRadarInputs<'a> {
    pub today: NaiveDate,
    pub last_13dg_sync_at: Option<DateTime<Utc>>,
    pub last_trials_sync_at: Option<DateTime<Utc>>,
    pub last_pdufa_sync_at: Option<DateTime<Utc>>,
    pub feed_filter: Option<DiscoveryFeedKind>,
    pub window_days: Option<i64>,
    pub public_only: bool,
    pub include_hidden: bool,
    pub held_asset_ids: &'a HashSet<AssetId>,
    pub held_tickers: &'a HashSet<String>,
    pub watchlist_asset_ids: &'a HashSet<AssetId>,
    pub watchlist_tickers: &'a HashSet<String>,
    pub clusters: Vec<ConvictionClusterCandidate>,
    pub filings_13dg: Vec<Discovery13dgFiling>,
    pub trial_inflections: Vec<DiscoveryTrialInflection>,
    pub pdufa_events: Vec<DiscoveryPdufaEvent>,
    pub dislocations: Vec<DislocationCandidate>,
    pub asset_ids_by_ticker: &'a HashMap<String, AssetId>,
    pub asset_names_by_ticker: &'a HashMap<String, String>,
    pub states_by_key: &'a HashMap<String, DiscoveryCandidateState>,
    pub scorecards_by_asset: &'a HashMap<AssetId, ScorecardCompactSummary>,
    pub ipo_status_by_key: &'a HashMap<String, IpoStatus>,
}

struct CandAcc {
    key: String,
    ticker: Option<String>,
    cusip: Option<String>,
    name: String,
    asset_id: Option<AssetId>,
    feeds: BTreeSet<DiscoveryFeedKind>,
    cluster: Option<ConvictionClusterDetail>,
    s13dg: Option<Schedule13dgDetail>,
    trial: Option<TrialInflectionDetail>,
    pdufa: Option<FdaPdufaDetail>,
    disloc: Option<DislocationDetail>,
}

fn entry_acc<'a>(
    map: &'a mut HashMap<String, CandAcc>,
    key: String,
    ticker: Option<String>,
    cusip: Option<String>,
    fb_name: String,
    names: &HashMap<String, String>,
    feed: DiscoveryFeedKind,
) -> &'a mut CandAcc {
    let acc = map.entry(key.clone()).or_insert_with(|| CandAcc {
        key,
        ticker: ticker.clone(),
        cusip: cusip.clone(),
        name: ticker
            .as_ref()
            .and_then(|t| names.get(t))
            .cloned()
            .unwrap_or(fb_name),
        asset_id: None,
        feeds: BTreeSet::new(),
        cluster: None,
        s13dg: None,
        trial: None,
        pdufa: None,
        disloc: None,
    });
    if acc.ticker.is_none() {
        acc.ticker = ticker;
    }
    if acc.cusip.is_none() {
        acc.cusip = cusip;
    }
    acc.feeds.insert(feed);
    acc
}

pub fn build_discovery_radar(inputs: DiscoveryRadarInputs<'_>) -> DiscoveryRadarResponse {
    let mut map: HashMap<String, CandAcc> = HashMap::new();
    let nt = |t: Option<&str>| {
        t.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_uppercase)
    };
    let win_cut = inputs
        .window_days
        .map(|d| inputs.today + Duration::days(d.clamp(1, 730)));

    for c in inputs.clusters {
        let (t, cu) = (nt(c.ticker.as_deref()), Some(c.detail.cusip.clone()));
        let key = canonical_candidate_key(t.as_deref(), cu.as_deref(), None);
        let acc = entry_acc(
            &mut map,
            key,
            t,
            cu,
            c.name,
            inputs.asset_names_by_ticker,
            ConvictionCluster,
        );
        if acc.asset_id.is_none() {
            acc.asset_id = c.asset_id;
        }
        acc.cluster = Some(c.detail);
    }

    let mut grp13: HashMap<String, Vec<Discovery13dgFiling>> = HashMap::new();
    for f in filter_recent_13dg_filings(&inputs.filings_13dg, inputs.today) {
        grp13
            .entry(canonical_candidate_key(
                nt(f.ticker.as_deref()).as_deref(),
                f.cusip.as_deref(),
                None,
            ))
            .or_default()
            .push(f);
    }
    for (key, mut fs) in grp13 {
        fs.sort_by(|a, b| {
            b.filing_date
                .cmp(&a.filing_date)
                .then_with(|| a.accession_number.cmp(&b.accession_number))
        });
        let (lfd, mp, act) = (
            fs[0].filing_date,
            fs.iter().filter_map(|f| f.ownership_pct).max(),
            fs.iter().any(|f| f.is_activist),
        );
        let (t, cu, cp) = (
            fs.iter().find_map(|f| nt(f.ticker.as_deref())),
            fs.iter().find_map(|f| f.cusip.clone()),
            fs[0].subject_company.clone(),
        );
        let acc = entry_acc(
            &mut map,
            key,
            t,
            cu,
            cp,
            inputs.asset_names_by_ticker,
            Schedule13dg,
        );
        acc.s13dg = Some(Schedule13dgDetail {
            filings: fs,
            latest_filing_date: lfd,
            max_ownership_pct: mp,
            has_activist_13d: act,
            days_since_latest: (inputs.today - lfd).num_days().max(0),
        });
    }

    let mut grp_tr: HashMap<String, Vec<DiscoveryTrialInflection>> = HashMap::new();
    for tr in filter_trial_inflections(&inputs.trial_inflections, inputs.today)
        .into_iter()
        .filter(|tr| {
            win_cut.is_none_or(|c| {
                tr.primary_completion_date
                    .is_some_and(|d| d >= inputs.today && d <= c)
            })
        })
    {
        grp_tr
            .entry(canonical_candidate_key(
                nt(tr.ticker.as_deref()).as_deref(),
                None,
                Some(&tr.nct_id),
            ))
            .or_default()
            .push(tr);
    }
    for (key, mut ts) in grp_tr {
        ts.sort_by(|a, b| {
            a.primary_completion_date
                .cmp(&b.primary_completion_date)
                .then_with(|| a.nct_id.cmp(&b.nct_id))
        });
        let t = ts.iter().find_map(|x| nt(x.ticker.as_deref()));
        let acc = entry_acc(
            &mut map,
            key,
            t,
            None,
            ts[0].sponsor_name.clone(),
            inputs.asset_names_by_ticker,
            TrialInflection,
        );
        acc.trial = Some(TrialInflectionDetail {
            nearest_primary_completion: ts.iter().filter_map(|x| x.primary_completion_date).min(),
            has_new_randomized_p2b3: ts.iter().any(|x| x.inflection_kind == NewRandomizedP2b3),
            has_imminent_readout: ts
                .iter()
                .any(|x| x.inflection_kind == ImminentReadout0To90d),
            has_pivotal_window: ts.iter().any(|x| x.inflection_kind == PivotalWindow3To12m),
            trials: ts,
        });
    }

    let mut grp_pd: HashMap<String, Vec<DiscoveryPdufaEvent>> = HashMap::new();
    for ev in inputs
        .pdufa_events
        .into_iter()
        .filter(|e| e.pdufa_date >= inputs.today && win_cut.is_none_or(|c| e.pdufa_date <= c))
    {
        let key = nt(ev.ticker.as_deref()).map_or_else(
            || ev.event_key.clone(),
            |t| canonical_candidate_key(Some(&t), None, None),
        );
        grp_pd.entry(key).or_default().push(ev);
    }
    for (key, mut evs) in grp_pd {
        evs.sort_by(|a, b| {
            a.pdufa_date
                .cmp(&b.pdufa_date)
                .then_with(|| a.event_key.cmp(&b.event_key))
        });
        let (nd, t, cp) = (
            evs[0].pdufa_date,
            evs.iter().find_map(|e| nt(e.ticker.as_deref())),
            evs[0].company_name.clone(),
        );
        let acc = entry_acc(
            &mut map,
            key,
            t,
            None,
            cp,
            inputs.asset_names_by_ticker,
            FdaPdufa,
        );
        acc.pdufa = Some(FdaPdufaDetail {
            events: evs,
            nearest_pdufa_date: nd,
            days_until_nearest: (nd - inputs.today).num_days().max(0),
        });
    }

    for d in inputs.dislocations {
        let t = d.ticker.trim().to_ascii_uppercase();
        let acc = entry_acc(
            &mut map,
            canonical_candidate_key(Some(&t), None, None),
            Some(t),
            None,
            d.name,
            inputs.asset_names_by_ticker,
            SpecialistDislocation,
        );
        if acc.asset_id.is_none() {
            acc.asset_id = Some(d.asset_id);
        }
        acc.disloc = Some(d.detail);
    }

    let (mut counts, mut visible) = (DiscoveryFeedCounts::default(), Vec::new());
    for mut acc in map.into_values() {
        acc.asset_id = acc.asset_id.or_else(|| {
            acc.ticker
                .as_ref()
                .and_then(|t| inputs.asset_ids_by_ticker.get(t).copied())
        });
        let hidden_state = inputs.states_by_key.get(&acc.key).cloned();
        if hidden_state
            .as_ref()
            .is_some_and(|s| s.is_active_hidden(inputs.today))
        {
            counts.hidden_count += 1;
            if !inputs.include_hidden {
                continue;
            }
        }
        let near_cat = match (
            acc.trial
                .as_ref()
                .and_then(|t| t.nearest_primary_completion),
            acc.pdufa.as_ref().map(|p| p.nearest_pdufa_date),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if (inputs.public_only && acc.ticker.is_none())
            || win_cut.is_some_and(|c| !near_cat.is_some_and(|d| d >= inputs.today && d <= c))
        {
            continue;
        }
        let feeds: Vec<_> = acc.feeds.iter().copied().collect();
        let (primary_feed, signal_score, headline) = score_and_headline(&acc);
        counts.total += 1;
        for fk in &feeds {
            match fk {
                ConvictionCluster => counts.conviction_cluster += 1,
                Schedule13dg => counts.schedule_13dg += 1,
                TrialInflection => counts.trial_inflection += 1,
                FdaPdufa => counts.fda_pdufa += 1,
                SpecialistDislocation => counts.specialist_dislocation += 1,
            }
        }
        if inputs.feed_filter.is_some_and(|f| !feeds.contains(&f)) {
            continue;
        }
        let is_held = acc
            .asset_id
            .is_some_and(|id| inputs.held_asset_ids.contains(&id))
            || acc
                .ticker
                .as_ref()
                .is_some_and(|t| inputs.held_tickers.contains(t));
        let in_watch = acc
            .asset_id
            .is_some_and(|id| inputs.watchlist_asset_ids.contains(&id))
            || acc
                .ticker
                .as_ref()
                .is_some_and(|t| inputs.watchlist_tickers.contains(t));
        let scorecard = acc
            .asset_id
            .and_then(|id| inputs.scorecards_by_asset.get(&id).cloned());
        let ipo_status = acc
            .cluster
            .as_ref()
            .and_then(|c| c.ipo_status.clone())
            .or_else(|| {
                acc.ticker.as_deref().and_then(|t| {
                    inputs
                        .ipo_status_by_key
                        .get(&t.to_ascii_uppercase())
                        .cloned()
                })
            })
            .or_else(|| {
                acc.cusip.as_deref().and_then(|c| {
                    inputs
                        .ipo_status_by_key
                        .get(&c.to_ascii_uppercase())
                        .cloned()
                })
            });

        visible.push(DiscoveryCandidate {
            candidate_key: acc.key,
            ticker: acc.ticker,
            cusip: acc.cusip,
            name: acc.name,
            asset_id: acc.asset_id,
            is_held,
            in_watchlist: in_watch,
            primary_feed,
            feeds,
            signal_score,
            headline,
            conviction_cluster: acc.cluster,
            schedule_13dg: acc.s13dg,
            trial_inflection: acc.trial,
            fda_pdufa: acc.pdufa,
            dislocation: acc.disloc,
            nearest_catalyst_date: near_cat,
            hidden_state,
            scorecard,
            ipo_status,
        });
    }
    visible.sort_by(|a, b| {
        b.signal_score
            .cmp(&a.signal_score)
            .then_with(|| a.ticker.cmp(&b.ticker))
            .then_with(|| a.name.cmp(&b.name))
    });
    DiscoveryRadarResponse {
        as_of: inputs.today,
        last_13dg_sync_at: inputs.last_13dg_sync_at,
        last_trials_sync_at: inputs.last_trials_sync_at,
        last_pdufa_sync_at: inputs.last_pdufa_sync_at,
        counts,
        candidates: visible,
    }
}

fn score_and_headline(acc: &CandAcc) -> (DiscoveryFeedKind, i32, String) {
    let (mut bf, mut bp, mut tot, mut hs) = (TrialInflection, i32::MIN, 0i32, Vec::new());
    let mut rec = |pts: i32, fk, h: String| {
        tot += pts;
        if pts > bp {
            (bp, bf) = (pts, fk);
        }
        hs.push(h);
    };
    if let Some(ref s) = acc.s13dg {
        let pts = pick(s.days_since_latest <= 14, 45, 32) + pick(s.has_activist_13d, 10, 0);
        let f = &s.filings[0];
        let pct = s.max_ownership_pct.map_or_else(
            || {
                pick(
                    f.form_type.to_ascii_uppercase().contains("/A"),
                    "amended stake",
                    ">5%",
                )
                .into()
            },
            |p| format!("{p:.1}%"),
        );
        let (fnm, ft, d) = (&f.fund_short_name, &f.form_type, s.days_since_latest);
        rec(pts, Schedule13dg, format!("{fnm} {ft} {pct} ({d}d ago)"));
    }
    if let Some(ref c) = acc.cluster {
        let deb = c
            .ipo_status
            .as_ref()
            .is_some_and(|s| s.is_ipo_debut_quarter)
            && c.new_or_big_add_count == 0;
        let pts = pick(deb, 22, 35)
            + (c.new_or_big_add_count as i32) * 8
            + (c.high_conviction_count as i32) * 5;
        let (shc, nac, mw) = (
            c.specialist_holders_count,
            c.new_or_big_add_count,
            c.max_fund_weight_pct,
        );
        let h = if deb {
            format!("IPO debut · {shc} specialist funds (pre-IPO/IPO positions, max {mw:.1}% wt)")
        } else {
            format!("{shc} specialist funds ({nac} NEW/ADD>=25%, max {mw:.1}% wt)")
        };
        rec(pts, ConvictionCluster, h);
    }
    if let Some(ref d) = acc.disloc {
        let pts = 35 + pick(d.max_fund_weight_pct >= dec!(2), 6, 0);
        let rw = if d.is_cash_flow_positive {
            "CF+".into()
        } else {
            d.runway_months
                .map_or_else(|| "healthy cash".into(), |m| format!("{m:.0}m runway"))
        };
        let (ret, hc) = (d.return_90d_pct, d.specialist_holders_count);
        rec(
            pts,
            SpecialistDislocation,
            format!("{ret:.1}% 90d, {rw}, {hc} specialist holders, 0 distress"),
        );
    }
    if let Some(ref p) = acc.pdufa {
        let pts = pick(p.days_until_nearest <= 90, 44, 34);
        let (f, npd, du) = (&p.events[0], p.nearest_pdufa_date, p.days_until_nearest);
        let (at, src) = (f.application_type.as_deref().unwrap_or("FDA"), &f.source);
        rec(pts, FdaPdufa, format!("PDUFA {npd} ({at}, {du}d) — {src}"));
    }
    if let Some(ref t) = acc.trial {
        let pts = pick(acc.ticker.is_some(), 30, 18)
            + if t.has_imminent_readout {
                10
            } else {
                pick(t.has_pivotal_window, 5, 0)
            };
        let f = &t.trials[0];
        let tm = f
            .primary_completion_date
            .map(|d| format!("PCD {d}"))
            .or_else(|| f.start_date.map(|d| format!("started {d}")))
            .unwrap_or_else(|| f.overall_status.clone());
        let (nid, ph, il) = (&f.nct_id, &f.phase, f.inflection_kind.label());
        rec(pts, TrialInflection, format!("{nid} {ph} ({il}, {tm})"));
    }
    if acc.feeds.len() > 1 {
        tot += ((acc.feeds.len() - 1) as i32) * 25;
    }
    if acc.ticker.is_some() {
        tot += 5;
    }
    (bf, tot, hs.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::discovery::DiscoveryStateKind;
    use crate::domain::funds::{FundHoldingDiff, FundQuarterSummary, PutCall};
    use crate::domain::research::{BiotechFinancials, TrialProtocolDetails};
    use crate::engine::research::compute_runway;
    use crate::engine::test_fixtures::{tracked_fund as make_fund, trial_hit, ymd as d};
    use crate::ids::TrackedFundId;

    fn hdiff(
        cu: &str,
        tk: &str,
        iss: &str,
        aid: Option<AssetId>,
        act: FPA,
        sdp: Option<Decimal>,
        wt: Decimal,
    ) -> FundHoldingDiff {
        FundHoldingDiff {
            cusip: cu.into(),
            put_call: PutCall::Equity,
            issuer_name: iss.into(),
            title_of_class: "COM".into(),
            ticker: Some(tk.into()),
            exchange: Some("NMS".into()),
            asset_id: aid,
            shares: dec!(100000),
            prior_shares: dec!(70000),
            share_delta: dec!(30000),
            share_delta_pct: sdp,
            value_usd: dec!(5000000),
            prior_value_usd: dec!(3500000),
            value_delta_usd: dec!(1500000),
            portfolio_weight_pct: wt,
            action: act,
        }
    }

    fn qsum(new_c: usize, add_c: usize, holdings: Vec<FundHoldingDiff>) -> FundQuarterSummary {
        FundQuarterSummary {
            period_of_report: d(2026, 9, 30),
            filing_date: d(2026, 11, 14),
            prior_period_of_report: Some(d(2026, 6, 30)),
            total_value_usd: dec!(100000000),
            prior_total_value_usd: Some(dec!(90000000)),
            total_positions: holdings.len(),
            new_count: new_c,
            added_count: add_c,
            unchanged_count: 0,
            trimmed_count: 0,
            exited_count: 0,
            holdings,
        }
    }

    #[test]
    fn conviction_clusters_require_two_new_adds_or_high_weight_and_exclude_held() {
        let (f1, f2, f3, held_id) = (
            make_fund("Baker Bros", FundCategory::BiotechSpecialist),
            make_fund("RA Capital", FundCategory::BiotechSpecialist),
            make_fund("Generalist", FundCategory::Generalist),
            AssetId::new(),
        );
        let s1 = qsum(
            1,
            1,
            vec![
                hdiff(
                    "92337R101",
                    "VERA",
                    "Vera Therapeutics",
                    None,
                    FPA::New,
                    None,
                    dec!(1.4),
                ),
                hdiff(
                    "92686J106",
                    "VKTX",
                    "Viking Therapeutics",
                    Some(held_id),
                    FPA::New,
                    None,
                    dec!(3.0),
                ),
            ],
        );
        let s2 = qsum(
            0,
            2,
            vec![
                hdiff(
                    "92337R101",
                    "VERA",
                    "Vera Therapeutics",
                    None,
                    FPA::Added,
                    Some(dec!(40)),
                    dec!(1.2),
                ),
                hdiff(
                    "000000999",
                    "NOPE",
                    "Ignored Biotech",
                    None,
                    FPA::Added,
                    Some(dec!(10)),
                    dec!(0.5),
                ),
            ],
        );
        let s3 = FundQuarterSummary {
            prior_total_value_usd: None,
            ..qsum(
                1,
                0,
                vec![hdiff(
                    "000000999",
                    "NOPE",
                    "Ignored Biotech",
                    None,
                    FPA::New,
                    None,
                    dec!(5.0),
                )],
            )
        };
        let lq = [
            FundLatestQuarter {
                fund: &f1,
                summary: &s1,
            },
            FundLatestQuarter {
                fund: &f2,
                summary: &s2,
            },
            FundLatestQuarter {
                fund: &f3,
                summary: &s3,
            },
        ];
        let cs = detect_conviction_clusters(
            &lq,
            &HashSet::from([held_id]),
            &HashSet::from(["VKTX".into()]),
        );
        assert!(
            cs.len() == 1
                && cs[0].ticker.as_deref() == Some("VERA")
                && cs[0].detail.new_or_big_add_count == 2
        );
    }

    #[test]
    fn trial_inflections_classify_randomized_start_and_pivotal_window() {
        let today = d(2026, 12, 17);
        let piv = ClinicalTrialSearchHit {
            brief_title: "Phase 3 Study of X".into(),
            sponsor: "Vera Therapeutics".into(),
            conditions: vec!["IgAN".into()],
            interventions: vec!["atacicept".into()],
            enrollment: Some(250),
            primary_completion_date: Some(d(2027, 6, 1)),
            ..trial_hit("NCT06000001", "PHASE3", "ACTIVE_NOT_RECRUITING")
        };
        assert_eq!(
            classify_trial_inflection(&piv, today),
            Some(PivotalWindow3To12m)
        );
        let nr = ClinicalTrialSearchHit {
            brief_title: "Phase 2b Randomized Study".into(),
            sponsor: "Structure Therapeutics".into(),
            conditions: vec!["Obesity".into()],
            interventions: vec!["GSBR-1290".into()],
            enrollment: Some(180),
            primary_completion_date: Some(d(2028, 8, 1)),
            protocol: Some(TrialProtocolDetails {
                start_date: Some(d(2026, 10, 15)),
                allocation: Some("RANDOMIZED".into()),
                ..Default::default()
            }),
            ..trial_hit("NCT06000002", "PHASE2", "RECRUITING")
        };
        assert_eq!(
            classify_trial_inflection(&nr, today),
            Some(NewRandomizedP2b3)
        );
    }

    #[test]
    fn specialist_dislocation_enforces_drawdown_runway_and_zero_distress() {
        let today = d(2026, 12, 17);
        let mut pxs = BTreeMap::from([
            (today - Duration::days(90), dec!(60)),
            (today - Duration::days(60), dec!(65)),
            (today, dec!(39.6)),
        ]);
        let mut fin = BiotechFinancials::empty(AssetId::new(), "USD");
        (
            fin.override_cash,
            fin.override_quarterly_burn,
            fin.override_updated_at,
        ) = (
            Some(dec!(500000000)),
            Some(dec!(50000000)),
            Some(Utc::now()),
        );
        let hl = compute_runway(&fin, today);
        let ev = |px, ok, p: &_| {
            evaluate_specialist_dislocation(p, Some(px), Some(&hl), ok, 2, dec!(3.1), today)
        };
        assert!(
            ev(dec!(39.6), true, &pxs).unwrap().return_90d_pct == dec!(-34.00)
                && ev(dec!(39.6), false, &pxs).is_none()
        );
        pxs.insert(today, dec!(51));
        assert!(ev(dec!(51), true, &pxs).is_none());
    }

    #[allow(clippy::too_many_arguments)]
    fn run_radar(
        today: NaiveDate,
        win: Option<i64>,
        pub_o: bool,
        inc_h: bool,
        f13: Vec<Discovery13dgFiling>,
        tri: Vec<DiscoveryTrialInflection>,
        pdufa: Vec<DiscoveryPdufaEvent>,
        ids: &HashMap<String, AssetId>,
        states: &HashMap<String, DiscoveryCandidateState>,
    ) -> DiscoveryRadarResponse {
        let (es, ei, en, esc, eipo) = (
            HashSet::new(),
            HashSet::new(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        );
        build_discovery_radar(DiscoveryRadarInputs {
            today,
            last_13dg_sync_at: None,
            last_trials_sync_at: None,
            last_pdufa_sync_at: None,
            feed_filter: None,
            window_days: win,
            public_only: pub_o,
            include_hidden: inc_h,
            held_asset_ids: &ei,
            held_tickers: &es,
            watchlist_asset_ids: &ei,
            watchlist_tickers: &es,
            clusters: Vec::new(),
            filings_13dg: f13,
            trial_inflections: tri,
            pdufa_events: pdufa,
            dislocations: Vec::new(),
            asset_ids_by_ticker: ids,
            asset_names_by_ticker: &en,
            states_by_key: states,
            scorecards_by_asset: &esc,
            ipo_status_by_key: &eipo,
        })
    }

    #[test]
    fn radar_merges_feeds_and_respects_dismiss_snooze_state() {
        let (today, aid) = (d(2026, 12, 17), AssetId::new());
        let f13 = vec![Discovery13dgFiling {
            accession_number: "0001-26-0001".into(),
            fund_id: TrackedFundId::new(),
            fund_short_name: "RA Capital".into(),
            form_type: "SC 13G".into(),
            filing_date: today - Duration::days(3),
            subject_company: "Structure Therapeutics".into(),
            subject_cik: None,
            cusip: None,
            ticker: Some("GPCR".into()),
            ownership_pct: Some(dec!(7.4)),
            is_activist: false,
            sec_url: "https://sec.gov/1".into(),
            fetched_at: Utc::now(),
        }];
        let tri = vec![DiscoveryTrialInflection {
            nct_id: "NCT06598765".into(),
            brief_title: "ACCESS-2".into(),
            sponsor_name: "Structure Therapeutics".into(),
            ticker: Some("GPCR".into()),
            phase: "PHASE2".into(),
            overall_status: "RECRUITING".into(),
            inflection_kind: NewRandomizedP2b3,
            conditions: vec!["Obesity".into()],
            interventions: vec!["GSBR-1290".into()],
            enrollment: Some(180),
            start_date: Some(today - Duration::days(30)),
            primary_completion_date: Some(d(2028, 1, 1)),
            allocation: Some("RANDOMIZED".into()),
            fetched_at: Utc::now(),
        }];
        let st = HashMap::from([(
            "ticker:GPCR".into(),
            DiscoveryCandidateState {
                candidate_key: "ticker:GPCR".into(),
                ticker: Some("GPCR".into()),
                state: DiscoveryStateKind::Snoozed,
                snooze_until: Some(today + Duration::days(10)),
                reason: "Wait for readout".into(),
                updated_at: Utc::now(),
            },
        )]);
        let ids = HashMap::from([("GPCR".into(), aid)]);
        let hid = run_radar(
            today,
            None,
            false,
            false,
            f13.clone(),
            tri.clone(),
            Vec::new(),
            &ids,
            &st,
        );
        assert!(hid.counts.hidden_count == 1 && hid.candidates.is_empty());
        let shown = run_radar(today, None, false, true, f13, tri, Vec::new(), &ids, &st);
        assert!(
            shown.candidates.len() == 1
                && shown.candidates[0].feeds.len() == 2
                && shown.candidates[0].asset_id == Some(aid)
        );
    }

    #[test]
    fn filter_13dg_excludes_sub_5pct_exit_amendments() {
        let today = d(2026, 12, 15);
        let mk = |acc: &str, form: &str, pct| Discovery13dgFiling {
            accession_number: acc.into(),
            fund_id: TrackedFundId::new(),
            fund_short_name: "RA Capital".into(),
            form_type: form.into(),
            filing_date: today - Duration::days(5),
            subject_company: "Test Bio".into(),
            subject_cik: None,
            cusip: None,
            ticker: Some("TEST".into()),
            ownership_pct: pct,
            is_activist: false,
            sec_url: "https://www.sec.gov/13g.htm".into(),
            fetched_at: Utc::now(),
        };
        let accs: Vec<_> = filter_recent_13dg_filings(
            &[
                mk("acc-exit", "SC 13G/A", Some(dec!(3.2))),
                mk("acc-active", "SC 13G", Some(dec!(7.4))),
                mk("acc-unknown", "SC 13G/A", None),
            ],
            today,
        )
        .into_iter()
        .map(|f| f.accession_number)
        .collect();
        assert_eq!(accs, vec!["acc-active", "acc-unknown"]);
    }

    #[test]
    fn radar_supports_imminent_0_to_90d_window_public_only_and_pdufa_feed() {
        let today = d(2026, 12, 23);
        let mut hit = trial_hit("NCT07000001", "PHASE3", "ACTIVE_NOT_RECRUITING");
        hit.primary_completion_date = Some(d(2027, 2, 15));
        assert_eq!(
            classify_trial_inflection(&hit, today),
            Some(ImminentReadout0To90d)
        );
        let ip = trial_hit_to_inflection(&hit, Some("VERA".into()), today, Utc::now()).unwrap();
        let ipr = DiscoveryTrialInflection {
            nct_id: "NCT07000002".into(),
            sponsor_name: "Stealth Private Bio".into(),
            ticker: None,
            ..ip.clone()
        };
        let ifar = DiscoveryTrialInflection {
            nct_id: "NCT07000003".into(),
            sponsor_name: "Far Biotech".into(),
            ticker: Some("FARB".into()),
            inflection_kind: PivotalWindow3To12m,
            primary_completion_date: Some(d(2027, 9, 15)),
            ..ip.clone()
        };
        let pd = DiscoveryPdufaEvent {
            event_key: "pdufa:agios:2027-02-01".into(),
            company_name: "Agios Pharmaceuticals".into(),
            ticker: Some("AGIO".into()),
            drug_name: Some("Mitapivat".into()),
            application_type: Some("sNDA".into()),
            pdufa_date: d(2027, 2, 1),
            headline: "Agios Announces New PDUFA Goal Date of February 1, 2027".into(),
            source: "GlobeNewswire".into(),
            source_url: None,
            published_at: Utc::now(),
            fetched_at: Utc::now(),
        };
        let r = run_radar(
            today,
            Some(90),
            true,
            false,
            Vec::new(),
            vec![ip, ipr, ifar],
            vec![pd],
            &HashMap::new(),
            &HashMap::new(),
        );
        let ts: Vec<_> = r.candidates.iter().map(|c| c.ticker.as_deref()).collect();
        assert!(
            ts.len() == 2
                && ts.contains(&Some("VERA"))
                && ts.contains(&Some("AGIO"))
                && r.counts.trial_inflection == 1
                && r.counts.fda_pdufa == 1
        );
    }
}
