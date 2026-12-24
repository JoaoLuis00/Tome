//! Pure, zero-I/O `Decimal` algorithms for the Opportunity Discovery Radar.
//!
//! Combines four high-signal feeds:
//! 1. 13F Fresh Conviction Clusters (specialist funds NEW or >=25% ADD, or >=2% weight; unheld only)
//! 2. Real-Time SEC Schedule 13G/13D (>5% stake) filings from tracked specialist funds
//! 3. Public-sponsor ClinicalTrials.gov Phase 2b/3 inflections
//! 4. Specialist-backed 90-day dislocations (-25% to -50%) with healthy runway & zero distress

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::domain::discovery::{
    ConvictionClusterDetail, Discovery13dgFiling, DiscoveryCandidate, DiscoveryCandidateState,
    DiscoveryFeedCounts, DiscoveryFeedKind, DiscoveryPdufaEvent, DiscoveryRadarResponse,
    DiscoveryTrialInflection, DislocationDetail, FdaPdufaDetail, Schedule13dgDetail,
    TrialInflectionDetail, TrialInflectionKind, canonical_candidate_key,
};
use crate::domain::funds::{FundCategory, FundPositionAction};
use crate::domain::research::{ClinicalTrialSearchHit, IpoStatus, RunwayStatus, RunwaySummary};
use crate::domain::scorecard::ScorecardCompactSummary;
use crate::engine::funds::{FundLatestQuarter, compute_smart_money_consensus};
use crate::ids::AssetId;

/// Feed 1 cluster candidate paired with optional resolved ticker/name/asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvictionClusterCandidate {
    pub ticker: Option<String>,
    pub name: String,
    pub asset_id: Option<AssetId>,
    pub detail: ConvictionClusterDetail,
}

/// Feed 4 dislocation candidate for a tracked/cached asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DislocationCandidate {
    pub asset_id: AssetId,
    pub ticker: String,
    pub name: String,
    pub detail: DislocationDetail,
}

/// Feed 1: Identify unheld biotech securities where `>= 2` enabled specialist biotech funds
/// opened `NEW` or `>= 25% ADD` positions in the latest quarter, or where at least 1 specialist
/// holds `>= 2%` portfolio weight.
pub fn detect_conviction_clusters(
    latest_quarters: &[FundLatestQuarter<'_>],
    held_asset_ids: &HashSet<AssetId>,
    held_tickers: &HashSet<String>,
) -> Vec<ConvictionClusterCandidate> {
    detect_conviction_clusters_with_ipo(
        latest_quarters,
        held_asset_ids,
        held_tickers,
        &HashMap::new(),
    )
}

/// Feed 1 detector that qualifies/discounts IPO debut-quarter 13F `NEW` appearances
/// so pre-IPO VC conversions do not fire false open-market `NEW/ADD` clusters.
pub fn detect_conviction_clusters_with_ipo(
    latest_quarters: &[FundLatestQuarter<'_>],
    held_asset_ids: &HashSet<AssetId>,
    held_tickers: &HashSet<String>,
    ipo_by_key: &HashMap<String, IpoStatus>,
) -> Vec<ConvictionClusterCandidate> {
    let specialist_quarters: Vec<FundLatestQuarter<'_>> = latest_quarters
        .iter()
        .filter(|fq| fq.fund.enabled && fq.fund.category == FundCategory::BiotechSpecialist)
        .map(|fq| FundLatestQuarter {
            fund: fq.fund,
            summary: fq.summary,
        })
        .collect();

    if specialist_quarters.is_empty() {
        return Vec::new();
    }

    let consensus = compute_smart_money_consensus(&specialist_quarters, false);
    let mut out = Vec::new();

    for row in consensus {
        if row.asset_id.is_some_and(|id| held_asset_ids.contains(&id)) {
            continue;
        }
        let norm_ticker = row
            .ticker
            .as_deref()
            .map(|t| t.trim().to_ascii_uppercase())
            .filter(|t| !t.is_empty());
        if let Some(ref ticker) = norm_ticker
            && held_tickers.contains(ticker)
        {
            continue;
        }
        if row.holders_count == 0 {
            continue;
        }

        let ipo_status = norm_ticker
            .as_deref()
            .and_then(|t| ipo_by_key.get(t))
            .or_else(|| ipo_by_key.get(&row.cusip.to_ascii_uppercase()))
            .cloned();
        let is_debut_quarter = ipo_status.as_ref().is_some_and(|s| s.is_ipo_debut_quarter);

        let mut new_or_big_add_count = 0_usize;
        let mut high_conviction_count = 0_usize;
        let mut max_fund_weight_pct = Decimal::ZERO;

        for fb in &row.funds {
            if fb.action == FundPositionAction::Exited {
                continue;
            }
            if fb.portfolio_weight_pct > max_fund_weight_pct {
                max_fund_weight_pct = fb.portfolio_weight_pct;
            }
            let is_new_or_big_add = (!is_debut_quarter && fb.action == FundPositionAction::New)
                || (fb.action == FundPositionAction::Added
                    && fb.share_delta_pct.is_some_and(|pct| pct >= dec!(25)));
            if is_new_or_big_add {
                new_or_big_add_count += 1;
            }
            if fb.portfolio_weight_pct >= dec!(2) {
                high_conviction_count += 1;
            }
        }

        if new_or_big_add_count >= 2 || high_conviction_count >= 1 {
            out.push(ConvictionClusterCandidate {
                ticker: row.ticker.clone(),
                name: row.issuer_name.clone(),
                asset_id: row.asset_id,
                detail: ConvictionClusterDetail {
                    cusip: row.cusip,
                    specialist_holders_count: row.holders_count,
                    new_or_big_add_count,
                    high_conviction_count,
                    max_fund_weight_pct,
                    total_specialist_value_usd: row.total_value_usd,
                    ipo_status,
                    funds: row.funds,
                },
            });
        }
    }

    out
}

/// Feed 2: Filter cached SEC Schedule 13G/13D (>5% stake) filings within the trailing 90 days,
/// excluding explicit sub-5% exit amendments.
pub fn filter_recent_13dg_filings(
    filings: &[Discovery13dgFiling],
    today: NaiveDate,
) -> Vec<Discovery13dgFiling> {
    let cutoff = today - Duration::days(90);
    let min_stake = Decimal::from(5);
    let mut recent: Vec<Discovery13dgFiling> = filings
        .iter()
        .filter(|f| f.filing_date >= cutoff && f.ownership_pct.is_none_or(|p| p >= min_stake))
        .cloned()
        .collect();
    recent.sort_by(|a, b| {
        b.filing_date
            .cmp(&a.filing_date)
            .then_with(|| a.accession_number.cmp(&b.accession_number))
    });
    recent
}

/// Feed 3: Classify whether a ClinicalTrials.gov hit represents an actionable Phase 2b/3
/// inflection: either a newly started randomized Phase 2b/3 trial (`[today-180d, today+30d]`)
/// or an active Phase 2/3 trial entering a `primary_completion_date` window 3-12 months out.
pub fn classify_trial_inflection(
    hit: &ClinicalTrialSearchHit,
    today: NaiveDate,
) -> Option<TrialInflectionKind> {
    let status = hit.overall_status.trim().to_ascii_uppercase();
    if !matches!(
        status.as_str(),
        "RECRUITING" | "ACTIVE_NOT_RECRUITING" | "NOT_YET_RECRUITING"
    ) {
        return None;
    }

    let phase_upper = hit.phase.trim().to_ascii_uppercase();
    let is_p2_or_p3 = phase_upper.contains("PHASE2")
        || phase_upper.contains("PHASE3")
        || phase_upper.contains("PHASE 2")
        || phase_upper.contains("PHASE 3");
    if !is_p2_or_p3 {
        return None;
    }

    let imminent_end = today + Duration::days(90);
    let win_end = today + Duration::days(365);
    if let Some(pcd) = hit.primary_completion_date
        && pcd >= today
        && pcd <= win_end
    {
        return Some(if pcd <= imminent_end {
            TrialInflectionKind::ImminentReadout0To90d
        } else {
            TrialInflectionKind::PivotalWindow3To12m
        });
    }

    let is_randomized = hit
        .protocol
        .as_ref()
        .and_then(|p| p.allocation.as_deref())
        .is_some_and(|alloc| {
            let up = alloc.to_ascii_uppercase();
            up.contains("RANDOMIZED")
                && !up.contains("NON_RANDOMIZED")
                && !up.contains("NON-RANDOMIZED")
        });

    if is_randomized {
        let recent_start = today - Duration::days(180);
        let future_grace = today + Duration::days(30);
        let started_recently = hit
            .protocol
            .as_ref()
            .and_then(|p| p.start_date)
            .is_some_and(|sd| sd >= recent_start && sd <= future_grace);
        let p2b_or_p3 = phase_upper.contains("PHASE3")
            || phase_upper.contains("PHASE 3")
            || hit.brief_title.to_ascii_lowercase().contains("phase 2b")
            || hit.enrollment.unwrap_or(0) >= 60;
        if started_recently && p2b_or_p3 {
            return Some(TrialInflectionKind::NewRandomizedP2b3);
        }
    }

    None
}

/// Feed 3: Convert a `ClinicalTrialSearchHit` into a cached `DiscoveryTrialInflection`
/// if it passes `classify_trial_inflection`.
pub fn trial_hit_to_inflection(
    hit: &ClinicalTrialSearchHit,
    ticker: Option<String>,
    today: NaiveDate,
    fetched_at: DateTime<Utc>,
) -> Option<DiscoveryTrialInflection> {
    let inflection_kind = classify_trial_inflection(hit, today)?;
    Some(DiscoveryTrialInflection {
        nct_id: hit.nct_id.clone(),
        brief_title: hit.brief_title.clone(),
        sponsor_name: hit.sponsor.clone(),
        ticker,
        phase: hit.phase.clone(),
        overall_status: hit.overall_status.clone(),
        inflection_kind,
        conditions: hit.conditions.clone(),
        interventions: hit.interventions.clone(),
        enrollment: hit.enrollment,
        start_date: hit.protocol.as_ref().and_then(|p| p.start_date),
        primary_completion_date: hit.primary_completion_date,
        allocation: hit.protocol.as_ref().and_then(|p| p.allocation.clone()),
        fetched_at,
    })
}

/// Keep only cached trial inflections still relevant relative to `today`,
/// dynamically promoting `PivotalWindow3To12m` rows into `ImminentReadout0To90d`
/// as their primary completion date enters the 0–90d window.
pub fn filter_trial_inflections(
    rows: &[DiscoveryTrialInflection],
    today: NaiveDate,
) -> Vec<DiscoveryTrialInflection> {
    let recent_start = today - Duration::days(210);
    let imminent_grace = today - Duration::days(7);
    let imminent_end = today + Duration::days(90);
    let win_end = today + Duration::days(370);
    rows.iter()
        .filter_map(|row| {
            let keep = match row.inflection_kind {
                TrialInflectionKind::ImminentReadout0To90d => row
                    .primary_completion_date
                    .is_some_and(|pcd| pcd >= imminent_grace && pcd <= win_end),
                TrialInflectionKind::PivotalWindow3To12m => row
                    .primary_completion_date
                    .is_some_and(|pcd| pcd >= today && pcd <= win_end),
                TrialInflectionKind::NewRandomizedP2b3 => {
                    row.start_date.is_none_or(|sd| sd >= recent_start)
                }
            };
            if !keep {
                return None;
            }
            let mut cloned = row.clone();
            if cloned.inflection_kind == TrialInflectionKind::PivotalWindow3To12m
                && cloned
                    .primary_completion_date
                    .is_some_and(|pcd| pcd >= today && pcd <= imminent_end)
            {
                cloned.inflection_kind = TrialInflectionKind::ImminentReadout0To90d;
            }
            Some(cloned)
        })
        .collect()
}

/// Feed 4: Evaluate whether a specialist-backed ticker qualifies as a healthy 25-50%
/// 90-day dislocation with healthy cash runway (>= 12m or CF+) and zero operational distress.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_specialist_dislocation(
    daily_prices: &BTreeMap<NaiveDate, Decimal>,
    latest_quote_price: Option<Decimal>,
    runway: Option<&RunwaySummary>,
    forensics_distress_is_none: bool,
    specialist_holders_count: usize,
    max_fund_weight_pct: Decimal,
    today: NaiveDate,
) -> Option<DislocationDetail> {
    if specialist_holders_count == 0 || !forensics_distress_is_none {
        return None;
    }

    let runway = runway?;
    let is_cf_pos = runway.status == RunwayStatus::CashFlowPositive;
    let healthy_runway = is_cf_pos || runway.runway_months.is_some_and(|m| m >= dec!(12));
    if !healthy_runway {
        return None;
    }

    // Reference price near today - 90d within [today - 110d, today - 70d].
    let target_90d = today - Duration::days(90);
    let min_90d = today - Duration::days(110);
    let max_90d = today - Duration::days(70);
    let price_90d_ago = daily_prices
        .range(min_90d..=max_90d)
        .filter(|&(_, p)| *p > Decimal::ZERO)
        .min_by_key(|(d, _)| (**d - target_90d).num_days().abs())
        .map(|(_, p)| *p)?;

    let latest_cutoff = today - Duration::days(14);
    let latest_price = latest_quote_price
        .filter(|&p| p > Decimal::ZERO)
        .or_else(|| {
            daily_prices
                .range(latest_cutoff..=today)
                .rev()
                .map(|(_, p)| *p)
                .find(|&p| p > Decimal::ZERO)
        })?;

    let hundred = dec!(100);
    let return_90d_pct = ((latest_price - price_90d_ago) / price_90d_ago * hundred).round_dp(2);
    // Qualifies when down 25% to 50% over 90 days.
    if return_90d_pct > dec!(-25) || return_90d_pct < dec!(-50) {
        return None;
    }

    let peak_cutoff = today - Duration::days(95);
    let peak_90d = daily_prices
        .range(peak_cutoff..=today)
        .map(|(_, p)| *p)
        .chain(std::iter::once(latest_price))
        .filter(|&p| p > Decimal::ZERO)
        .max();
    let drawdown_from_90d_high_pct = peak_90d.and_then(|pk| {
        if pk > Decimal::ZERO {
            Some(((latest_price - pk) / pk * hundred).round_dp(2))
        } else {
            None
        }
    });

    Some(DislocationDetail {
        return_90d_pct,
        drawdown_from_90d_high_pct,
        latest_price,
        price_90d_ago,
        runway_months: runway.runway_months,
        is_cash_flow_positive: is_cf_pos,
        specialist_holders_count,
        max_fund_weight_pct,
        forensics_distress: "none".to_string(),
    })
}

/// Inputs required to assemble the unified `DiscoveryRadarResponse`.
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

struct CandidateAccumulator {
    candidate_key: String,
    ticker: Option<String>,
    cusip: Option<String>,
    name: String,
    asset_id: Option<AssetId>,
    feeds: BTreeSet<DiscoveryFeedKind>,
    conviction_cluster: Option<ConvictionClusterDetail>,
    schedule_13dg: Option<Schedule13dgDetail>,
    trial_inflection: Option<TrialInflectionDetail>,
    fda_pdufa: Option<FdaPdufaDetail>,
    dislocation: Option<DislocationDetail>,
}

impl CandidateAccumulator {
    fn new(candidate_key: String, ticker: Option<String>, name: String) -> Self {
        Self {
            candidate_key,
            ticker,
            cusip: None,
            name,
            asset_id: None,
            feeds: BTreeSet::new(),
            conviction_cluster: None,
            schedule_13dg: None,
            trial_inflection: None,
            fda_pdufa: None,
            dislocation: None,
        }
    }
}

/// Merge all four high-signal feeds, deduplicate by canonical candidate key, apply
/// persistent dismiss/snooze filtering, and rank by signal confluence and strength.
pub fn build_discovery_radar(inputs: DiscoveryRadarInputs<'_>) -> DiscoveryRadarResponse {
    let mut map: HashMap<String, CandidateAccumulator> = HashMap::new();

    let norm_ticker = |t: Option<&str>| -> Option<String> {
        t.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_uppercase())
    };

    // 1. Conviction Clusters (unheld only, already filtered by detect_conviction_clusters)
    for c in inputs.clusters {
        let ticker = norm_ticker(c.ticker.as_deref());
        let cusip = Some(c.detail.cusip.clone());
        let key = canonical_candidate_key(ticker.as_deref(), cusip.as_deref(), None);
        let acc = map.entry(key.clone()).or_insert_with(|| {
            let name = ticker
                .as_ref()
                .and_then(|t| inputs.asset_names_by_ticker.get(t))
                .cloned()
                .unwrap_or_else(|| c.name.clone());
            CandidateAccumulator::new(key, ticker.clone(), name)
        });
        if acc.ticker.is_none() {
            acc.ticker = ticker;
        }
        if acc.cusip.is_none() {
            acc.cusip = cusip;
        }
        if acc.asset_id.is_none() {
            acc.asset_id = c.asset_id;
        }
        acc.feeds.insert(DiscoveryFeedKind::ConvictionCluster);
        acc.conviction_cluster = Some(c.detail);
    }

    // 2. Real-Time Schedule 13D/13G (>5% stakes) grouped by canonical candidate
    let recent_13dg = filter_recent_13dg_filings(&inputs.filings_13dg, inputs.today);
    let mut grouped_13dg: HashMap<String, Vec<Discovery13dgFiling>> = HashMap::new();
    for f in recent_13dg {
        let ticker = norm_ticker(f.ticker.as_deref());
        let key = canonical_candidate_key(ticker.as_deref(), f.cusip.as_deref(), None);
        grouped_13dg.entry(key).or_default().push(f);
    }
    for (key, mut filings) in grouped_13dg {
        filings.sort_by(|a, b| {
            b.filing_date
                .cmp(&a.filing_date)
                .then_with(|| a.accession_number.cmp(&b.accession_number))
        });
        let latest_filing_date = filings[0].filing_date;
        let days_since_latest = (inputs.today - latest_filing_date).num_days().max(0);
        let max_ownership_pct = filings.iter().filter_map(|f| f.ownership_pct).max();
        let has_activist_13d = filings.iter().any(|f| f.is_activist);
        let ticker = filings
            .iter()
            .find_map(|f| norm_ticker(f.ticker.as_deref()));
        let cusip = filings.iter().find_map(|f| f.cusip.clone());
        let company = filings[0].subject_company.clone();

        let acc = map.entry(key.clone()).or_insert_with(|| {
            let name = ticker
                .as_ref()
                .and_then(|t| inputs.asset_names_by_ticker.get(t))
                .cloned()
                .unwrap_or(company);
            CandidateAccumulator::new(key, ticker.clone(), name)
        });
        if acc.ticker.is_none() {
            acc.ticker = ticker;
        }
        if acc.cusip.is_none() {
            acc.cusip = cusip;
        }
        acc.feeds.insert(DiscoveryFeedKind::Schedule13dg);
        acc.schedule_13dg = Some(Schedule13dgDetail {
            filings,
            latest_filing_date,
            max_ownership_pct,
            has_activist_13d,
            days_since_latest,
        });
    }

    // 3. Public-Sponsor Clinical Trial Inflections grouped by ticker or NCT
    let window_cutoff = inputs
        .window_days
        .map(|d| inputs.today + Duration::days(d.clamp(1, 730)));
    let active_trials: Vec<DiscoveryTrialInflection> =
        filter_trial_inflections(&inputs.trial_inflections, inputs.today)
            .into_iter()
            .filter(|tr| match window_cutoff {
                Some(cutoff) => tr
                    .primary_completion_date
                    .is_some_and(|pcd| pcd >= inputs.today && pcd <= cutoff),
                None => true,
            })
            .collect();
    let mut grouped_trials: HashMap<String, Vec<DiscoveryTrialInflection>> = HashMap::new();
    for tr in active_trials {
        let ticker = norm_ticker(tr.ticker.as_deref());
        let key = canonical_candidate_key(ticker.as_deref(), None, Some(&tr.nct_id));
        grouped_trials.entry(key).or_default().push(tr);
    }
    for (key, mut trials) in grouped_trials {
        trials.sort_by(|a, b| {
            a.primary_completion_date
                .cmp(&b.primary_completion_date)
                .then_with(|| a.nct_id.cmp(&b.nct_id))
        });
        let nearest_primary_completion = trials
            .iter()
            .filter_map(|t| t.primary_completion_date)
            .min();
        let has_new_randomized_p2b3 = trials
            .iter()
            .any(|t| t.inflection_kind == TrialInflectionKind::NewRandomizedP2b3);
        let has_imminent_readout = trials
            .iter()
            .any(|t| t.inflection_kind == TrialInflectionKind::ImminentReadout0To90d);
        let has_pivotal_window = trials
            .iter()
            .any(|t| t.inflection_kind == TrialInflectionKind::PivotalWindow3To12m);
        let ticker = trials.iter().find_map(|t| norm_ticker(t.ticker.as_deref()));
        let sponsor_name = trials[0].sponsor_name.clone();

        let acc = map.entry(key.clone()).or_insert_with(|| {
            let name = ticker
                .as_ref()
                .and_then(|t| inputs.asset_names_by_ticker.get(t))
                .cloned()
                .unwrap_or(sponsor_name);
            CandidateAccumulator::new(key, ticker.clone(), name)
        });
        if acc.ticker.is_none() {
            acc.ticker = ticker;
        }
        acc.feeds.insert(DiscoveryFeedKind::TrialInflection);
        acc.trial_inflection = Some(TrialInflectionDetail {
            trials,
            nearest_primary_completion,
            has_new_randomized_p2b3,
            has_imminent_readout,
            has_pivotal_window,
        });
    }

    // 4. Upcoming FDA PDUFA Target Action Dates (untracked wire disclosures + watchlisted catalysts)
    let mut grouped_pdufa: HashMap<String, Vec<DiscoveryPdufaEvent>> = HashMap::new();
    for ev in inputs.pdufa_events {
        if ev.pdufa_date < inputs.today {
            continue;
        }
        if let Some(cutoff) = window_cutoff
            && ev.pdufa_date > cutoff
        {
            continue;
        }
        let ticker = norm_ticker(ev.ticker.as_deref());
        let key = if let Some(ref t) = ticker {
            canonical_candidate_key(Some(t), None, None)
        } else {
            ev.event_key.clone()
        };
        grouped_pdufa.entry(key).or_default().push(ev);
    }
    for (key, mut events) in grouped_pdufa {
        events.sort_by(|a, b| {
            a.pdufa_date
                .cmp(&b.pdufa_date)
                .then_with(|| a.event_key.cmp(&b.event_key))
        });
        let nearest_pdufa_date = events[0].pdufa_date;
        let days_until_nearest = (nearest_pdufa_date - inputs.today).num_days().max(0);
        let ticker = events.iter().find_map(|e| norm_ticker(e.ticker.as_deref()));
        let company_name = events[0].company_name.clone();

        let acc = map.entry(key.clone()).or_insert_with(|| {
            let name = ticker
                .as_ref()
                .and_then(|t| inputs.asset_names_by_ticker.get(t))
                .cloned()
                .unwrap_or(company_name);
            CandidateAccumulator::new(key, ticker.clone(), name)
        });
        if acc.ticker.is_none() {
            acc.ticker = ticker;
        }
        acc.feeds.insert(DiscoveryFeedKind::FdaPdufa);
        acc.fda_pdufa = Some(FdaPdufaDetail {
            events,
            nearest_pdufa_date,
            days_until_nearest,
        });
    }

    // 5. Specialist-Backed Dislocations
    for d in inputs.dislocations {
        let ticker = d.ticker.trim().to_ascii_uppercase();
        let key = canonical_candidate_key(Some(&ticker), None, None);
        let acc = map.entry(key.clone()).or_insert_with(|| {
            CandidateAccumulator::new(key, Some(ticker.clone()), d.name.clone())
        });
        if acc.asset_id.is_none() {
            acc.asset_id = Some(d.asset_id);
        }
        acc.feeds.insert(DiscoveryFeedKind::SpecialistDislocation);
        acc.dislocation = Some(d.detail);
    }

    let mut counts = DiscoveryFeedCounts::default();
    let mut visible = Vec::new();

    for mut acc in map.into_values() {
        if acc.asset_id.is_none()
            && let Some(ref t) = acc.ticker
        {
            acc.asset_id = inputs.asset_ids_by_ticker.get(t).copied();
        }
        let is_held = acc
            .asset_id
            .is_some_and(|id| inputs.held_asset_ids.contains(&id))
            || acc
                .ticker
                .as_ref()
                .is_some_and(|t| inputs.held_tickers.contains(t));
        let in_watchlist = acc
            .asset_id
            .is_some_and(|id| inputs.watchlist_asset_ids.contains(&id))
            || acc
                .ticker
                .as_ref()
                .is_some_and(|t| inputs.watchlist_tickers.contains(t));

        let hidden_state = inputs.states_by_key.get(&acc.candidate_key).cloned();
        let is_hidden = hidden_state
            .as_ref()
            .is_some_and(|s| s.is_active_hidden(inputs.today));
        if is_hidden {
            counts.hidden_count += 1;
            if !inputs.include_hidden {
                continue;
            }
        }

        let nearest_catalyst_date = match (
            acc.trial_inflection
                .as_ref()
                .and_then(|t| t.nearest_primary_completion),
            acc.fda_pdufa.as_ref().map(|p| p.nearest_pdufa_date),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };

        if inputs.public_only && acc.ticker.is_none() {
            continue;
        }
        if let Some(cutoff) = window_cutoff
            && !nearest_catalyst_date.is_some_and(|d| d >= inputs.today && d <= cutoff)
        {
            continue;
        }

        let feeds: Vec<DiscoveryFeedKind> = acc.feeds.iter().copied().collect();
        let (primary_feed, signal_score, headline) = score_and_headline(&acc);

        counts.total += 1;
        for fk in &feeds {
            match fk {
                DiscoveryFeedKind::ConvictionCluster => counts.conviction_cluster += 1,
                DiscoveryFeedKind::Schedule13dg => counts.schedule_13dg += 1,
                DiscoveryFeedKind::TrialInflection => counts.trial_inflection += 1,
                DiscoveryFeedKind::FdaPdufa => counts.fda_pdufa += 1,
                DiscoveryFeedKind::SpecialistDislocation => counts.specialist_dislocation += 1,
            }
        }

        if let Some(filter) = inputs.feed_filter
            && !feeds.contains(&filter)
        {
            continue;
        }

        let scorecard = acc
            .asset_id
            .and_then(|id| inputs.scorecards_by_asset.get(&id).cloned());
        let ipo_status = acc
            .conviction_cluster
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
            candidate_key: acc.candidate_key,
            ticker: acc.ticker,
            cusip: acc.cusip,
            name: acc.name,
            asset_id: acc.asset_id,
            is_held,
            in_watchlist,
            primary_feed,
            feeds,
            signal_score,
            headline,
            conviction_cluster: acc.conviction_cluster,
            schedule_13dg: acc.schedule_13dg,
            trial_inflection: acc.trial_inflection,
            fda_pdufa: acc.fda_pdufa,
            dislocation: acc.dislocation,
            nearest_catalyst_date,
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

fn score_and_headline(acc: &CandidateAccumulator) -> (DiscoveryFeedKind, i32, String) {
    let mut best_feed = DiscoveryFeedKind::TrialInflection;
    let mut best_part = i32::MIN;
    let mut total = 0_i32;
    let mut headlines: Vec<String> = Vec::new();

    if let Some(ref s) = acc.schedule_13dg {
        let mut pts = if s.days_since_latest <= 14 { 45 } else { 32 };
        if s.has_activist_13d {
            pts += 10;
        }
        total += pts;
        if pts > best_part {
            best_part = pts;
            best_feed = DiscoveryFeedKind::Schedule13dg;
        }
        let first = &s.filings[0];
        let pct_str = s
            .max_ownership_pct
            .map(|p| format!("{p:.1}%"))
            .unwrap_or_else(|| {
                if first.form_type.to_ascii_uppercase().contains("/A") {
                    "amended stake".to_string()
                } else {
                    ">5%".to_string()
                }
            });
        headlines.push(format!(
            "{} {} {} ({}d ago)",
            first.fund_short_name, first.form_type, pct_str, s.days_since_latest
        ));
    }

    if let Some(ref c) = acc.conviction_cluster {
        let is_debut = c
            .ipo_status
            .as_ref()
            .is_some_and(|s| s.is_ipo_debut_quarter);
        let base_pts = if is_debut && c.new_or_big_add_count == 0 {
            22
        } else {
            35
        };
        let pts =
            base_pts + (c.new_or_big_add_count as i32) * 8 + (c.high_conviction_count as i32) * 5;
        total += pts;
        if pts > best_part {
            best_part = pts;
            best_feed = DiscoveryFeedKind::ConvictionCluster;
        }
        if is_debut && c.new_or_big_add_count == 0 {
            headlines.push(format!(
                "IPO debut · {} specialist funds (pre-IPO/IPO positions, max {:.1}% wt)",
                c.specialist_holders_count, c.max_fund_weight_pct
            ));
        } else {
            headlines.push(format!(
                "{} specialist funds ({} NEW/ADD>=25%, max {:.1}% wt)",
                c.specialist_holders_count, c.new_or_big_add_count, c.max_fund_weight_pct
            ));
        }
    }

    if let Some(ref d) = acc.dislocation {
        let pts = 35
            + if d.max_fund_weight_pct >= dec!(2) {
                6
            } else {
                0
            };
        total += pts;
        if pts > best_part {
            best_part = pts;
            best_feed = DiscoveryFeedKind::SpecialistDislocation;
        }
        let runway_txt = if d.is_cash_flow_positive {
            "CF+".to_string()
        } else {
            d.runway_months
                .map(|m| format!("{:.0}m runway", m))
                .unwrap_or_else(|| "healthy cash".into())
        };
        headlines.push(format!(
            "{:.1}% 90d, {}, {} specialist holders, 0 distress",
            d.return_90d_pct, runway_txt, d.specialist_holders_count
        ));
    }

    if let Some(ref p) = acc.fda_pdufa {
        let pts = if p.days_until_nearest <= 90 { 44 } else { 34 };
        total += pts;
        if pts > best_part {
            best_part = pts;
            best_feed = DiscoveryFeedKind::FdaPdufa;
        }
        let first = &p.events[0];
        let app = first.application_type.as_deref().unwrap_or("FDA");
        headlines.push(format!(
            "PDUFA {} ({app}, {}d) — {}",
            p.nearest_pdufa_date, p.days_until_nearest, first.source
        ));
    }

    if let Some(ref t) = acc.trial_inflection {
        let mut pts = if acc.ticker.is_some() { 30 } else { 18 };
        if t.has_imminent_readout {
            pts += 10;
        } else if t.has_pivotal_window {
            pts += 5;
        }
        total += pts;
        if pts > best_part {
            best_feed = DiscoveryFeedKind::TrialInflection;
        }
        let first = &t.trials[0];
        let timing = first
            .primary_completion_date
            .map(|d| format!("PCD {d}"))
            .or_else(|| first.start_date.map(|d| format!("started {d}")))
            .unwrap_or_else(|| first.overall_status.clone());
        headlines.push(format!(
            "{} {} ({}, {})",
            first.nct_id,
            first.phase,
            first.inflection_kind.label(),
            timing
        ));
    }

    if acc.feeds.len() > 1 {
        total += ((acc.feeds.len() - 1) as i32) * 25;
    }
    if acc.ticker.is_some() {
        total += 5;
    }

    (best_feed, total, headlines.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::discovery::DiscoveryStateKind;
    use crate::domain::funds::{FundHoldingDiff, FundQuarterSummary, PutCall};
    use crate::domain::research::TrialProtocolDetails;
    use crate::engine::test_fixtures::{tracked_fund as make_fund, trial_hit, ymd as d};
    use crate::ids::TrackedFundId;

    fn make_holding_diff(
        cusip: &str,
        ticker: &str,
        issuer: &str,
        asset_id: Option<AssetId>,
        action: FundPositionAction,
        share_delta_pct: Option<Decimal>,
        weight_pct: Decimal,
    ) -> FundHoldingDiff {
        FundHoldingDiff {
            cusip: cusip.into(),
            put_call: PutCall::Equity,
            issuer_name: issuer.into(),
            title_of_class: "COM".into(),
            ticker: Some(ticker.into()),
            exchange: Some("NMS".into()),
            asset_id,
            shares: dec!(100000),
            prior_shares: dec!(70000),
            share_delta: dec!(30000),
            share_delta_pct,
            value_usd: dec!(5000000),
            prior_value_usd: dec!(3500000),
            value_delta_usd: dec!(1500000),
            portfolio_weight_pct: weight_pct,
            action,
        }
    }

    fn q_summary(
        new_count: usize,
        added_count: usize,
        holdings: Vec<FundHoldingDiff>,
    ) -> FundQuarterSummary {
        FundQuarterSummary {
            period_of_report: d(2026, 9, 30),
            filing_date: d(2026, 11, 14),
            prior_period_of_report: Some(d(2026, 6, 30)),
            total_value_usd: dec!(100000000),
            prior_total_value_usd: Some(dec!(90000000)),
            total_positions: holdings.len(),
            new_count,
            added_count,
            unchanged_count: 0,
            trimmed_count: 0,
            exited_count: 0,
            holdings,
        }
    }

    #[test]
    fn conviction_clusters_require_two_new_adds_or_high_weight_and_exclude_held() {
        let f1 = make_fund("Baker Bros", FundCategory::BiotechSpecialist);
        let f2 = make_fund("RA Capital", FundCategory::BiotechSpecialist);
        let f3 = make_fund("Generalist", FundCategory::Generalist);
        let held_id = AssetId::new();
        let s1 = q_summary(
            1,
            1,
            vec![
                make_holding_diff(
                    "92337R101",
                    "VERA",
                    "Vera Therapeutics",
                    None,
                    FundPositionAction::New,
                    None,
                    dec!(1.4),
                ),
                make_holding_diff(
                    "92686J106",
                    "VKTX",
                    "Viking Therapeutics",
                    Some(held_id),
                    FundPositionAction::New,
                    None,
                    dec!(3.0),
                ),
            ],
        );
        let s2 = q_summary(
            0,
            2,
            vec![
                make_holding_diff(
                    "92337R101",
                    "VERA",
                    "Vera Therapeutics",
                    None,
                    FundPositionAction::Added,
                    Some(dec!(40)),
                    dec!(1.2),
                ),
                make_holding_diff(
                    "000000999",
                    "NOPE",
                    "Ignored Biotech",
                    None,
                    FundPositionAction::Added,
                    Some(dec!(10)),
                    dec!(0.5),
                ),
            ],
        );
        let s3 = FundQuarterSummary {
            prior_total_value_usd: None,
            ..q_summary(
                1,
                0,
                vec![make_holding_diff(
                    "000000999",
                    "NOPE",
                    "Ignored Biotech",
                    None,
                    FundPositionAction::New,
                    None,
                    dec!(5.0),
                )],
            )
        };
        let quarters = vec![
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
        let clusters = detect_conviction_clusters(
            &quarters,
            &HashSet::from([held_id]),
            &HashSet::from(["VKTX".to_string()]),
        );
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].ticker.as_deref(), Some("VERA"));
        assert_eq!(clusters[0].detail.new_or_big_add_count, 2);
    }

    #[test]
    fn trial_inflections_classify_randomized_start_and_pivotal_window() {
        let today = d(2026, 12, 17);
        let pivotal = ClinicalTrialSearchHit {
            brief_title: "Phase 3 Study of X".into(),
            sponsor: "Vera Therapeutics".into(),
            conditions: vec!["IgAN".into()],
            interventions: vec!["atacicept".into()],
            enrollment: Some(250),
            primary_completion_date: Some(d(2027, 6, 1)),
            ..trial_hit("NCT06000001", "PHASE3", "ACTIVE_NOT_RECRUITING")
        };
        assert_eq!(
            classify_trial_inflection(&pivotal, today),
            Some(TrialInflectionKind::PivotalWindow3To12m)
        );

        let new_rand = ClinicalTrialSearchHit {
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
            classify_trial_inflection(&new_rand, today),
            Some(TrialInflectionKind::NewRandomizedP2b3)
        );
    }

    #[test]
    fn specialist_dislocation_enforces_drawdown_runway_and_zero_distress() {
        use crate::domain::research::BiotechFinancials;
        use crate::engine::research::compute_runway;

        let today = d(2026, 12, 17);
        let mut prices = BTreeMap::new();
        prices.insert(today - Duration::days(90), dec!(60));
        prices.insert(today - Duration::days(60), dec!(65));
        prices.insert(today, dec!(39.6)); // -34%

        let mut fin = BiotechFinancials::empty(AssetId::new(), "USD");
        fin.override_cash = Some(dec!(500000000));
        fin.override_quarterly_burn = Some(dec!(50000000));
        fin.override_updated_at = Some(Utc::now());
        let healthy = compute_runway(&fin, today);

        let hit = evaluate_specialist_dislocation(
            &prices,
            Some(dec!(39.6)),
            Some(&healthy),
            true,
            2,
            dec!(3.1),
            today,
        )
        .expect("should qualify");
        assert_eq!(hit.return_90d_pct, dec!(-34.00));

        // Distress present -> disqualified
        assert!(
            evaluate_specialist_dislocation(
                &prices,
                Some(dec!(39.6)),
                Some(&healthy),
                false,
                2,
                dec!(3.1),
                today,
            )
            .is_none()
        );

        // Shallow -15% -> disqualified
        prices.insert(today, dec!(51));
        assert!(
            evaluate_specialist_dislocation(
                &prices,
                Some(dec!(51)),
                Some(&healthy),
                true,
                2,
                dec!(3.1),
                today,
            )
            .is_none()
        );
    }

    #[test]
    fn radar_merges_feeds_and_respects_dismiss_snooze_state() {
        let today = d(2026, 12, 17);
        let fund_id = TrackedFundId::new();
        let asset_id = AssetId::new();

        let filings_13dg = vec![Discovery13dgFiling {
            accession_number: "0001-26-0001".into(),
            fund_id,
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
        let trial_inflections = vec![DiscoveryTrialInflection {
            nct_id: "NCT06598765".into(),
            brief_title: "ACCESS-2".into(),
            sponsor_name: "Structure Therapeutics".into(),
            ticker: Some("GPCR".into()),
            phase: "PHASE2".into(),
            overall_status: "RECRUITING".into(),
            inflection_kind: TrialInflectionKind::NewRandomizedP2b3,
            conditions: vec!["Obesity".into()],
            interventions: vec!["GSBR-1290".into()],
            enrollment: Some(180),
            start_date: Some(today - Duration::days(30)),
            primary_completion_date: Some(d(2028, 1, 1)),
            allocation: Some("RANDOMIZED".into()),
            fetched_at: Utc::now(),
        }];

        let mut states = HashMap::new();
        states.insert(
            "ticker:GPCR".into(),
            DiscoveryCandidateState {
                candidate_key: "ticker:GPCR".into(),
                ticker: Some("GPCR".into()),
                state: DiscoveryStateKind::Snoozed,
                snooze_until: Some(today + Duration::days(10)),
                reason: "Wait for readout".into(),
                updated_at: Utc::now(),
            },
        );

        let asset_ids_by_ticker = HashMap::from([("GPCR".to_string(), asset_id)]);
        let asset_names_by_ticker = HashMap::new();
        let empty_set = HashSet::new();
        let empty_ids = HashSet::new();
        let scorecards = HashMap::new();
        let empty_ipo = HashMap::new();

        let hidden_resp = build_discovery_radar(DiscoveryRadarInputs {
            today,
            last_13dg_sync_at: None,
            last_trials_sync_at: None,
            last_pdufa_sync_at: None,
            feed_filter: None,
            window_days: None,
            public_only: false,
            include_hidden: false,
            held_asset_ids: &empty_ids,
            held_tickers: &empty_set,
            watchlist_asset_ids: &empty_ids,
            watchlist_tickers: &empty_set,
            clusters: Vec::new(),
            filings_13dg: filings_13dg.clone(),
            trial_inflections: trial_inflections.clone(),
            pdufa_events: Vec::new(),
            dislocations: Vec::new(),
            asset_ids_by_ticker: &asset_ids_by_ticker,
            asset_names_by_ticker: &asset_names_by_ticker,
            states_by_key: &states,
            scorecards_by_asset: &scorecards,
            ipo_status_by_key: &empty_ipo,
        });
        assert_eq!(hidden_resp.counts.hidden_count, 1);
        assert!(hidden_resp.candidates.is_empty());

        let shown_resp = build_discovery_radar(DiscoveryRadarInputs {
            today,
            last_13dg_sync_at: None,
            last_trials_sync_at: None,
            last_pdufa_sync_at: None,
            feed_filter: None,
            window_days: None,
            public_only: false,
            include_hidden: true,
            held_asset_ids: &empty_ids,
            held_tickers: &empty_set,
            watchlist_asset_ids: &empty_ids,
            watchlist_tickers: &empty_set,
            clusters: Vec::new(),
            filings_13dg,
            trial_inflections,
            pdufa_events: Vec::new(),
            dislocations: Vec::new(),
            asset_ids_by_ticker: &asset_ids_by_ticker,
            asset_names_by_ticker: &asset_names_by_ticker,
            states_by_key: &states,
            scorecards_by_asset: &scorecards,
            ipo_status_by_key: &empty_ipo,
        });
        assert_eq!(shown_resp.candidates.len(), 1);
        assert_eq!(shown_resp.candidates[0].feeds.len(), 2);
        assert_eq!(shown_resp.candidates[0].asset_id, Some(asset_id));
    }

    #[test]
    fn filter_13dg_excludes_sub_5pct_exit_amendments() {
        let today = d(2026, 12, 15);
        let mk = |acc: &str, form: &str, pct: Option<Decimal>| Discovery13dgFiling {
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
        let filtered = filter_recent_13dg_filings(
            &[
                mk("acc-exit", "SC 13G/A", Some(dec!(3.2))),
                mk("acc-active", "SC 13G", Some(dec!(7.4))),
                mk("acc-unknown", "SC 13G/A", None),
            ],
            today,
        );
        let accs: Vec<&str> = filtered
            .iter()
            .map(|f| f.accession_number.as_str())
            .collect();
        assert_eq!(accs, vec!["acc-active", "acc-unknown"]);
    }

    #[test]
    fn radar_supports_imminent_0_to_90d_window_public_only_and_pdufa_feed() {
        let today = d(2026, 12, 23);
        let mut imminent_hit = trial_hit("NCT07000001", "PHASE3", "ACTIVE_NOT_RECRUITING");
        imminent_hit.primary_completion_date = Some(d(2027, 2, 15));
        assert_eq!(
            classify_trial_inflection(&imminent_hit, today),
            Some(TrialInflectionKind::ImminentReadout0To90d)
        );
        let inf_public =
            trial_hit_to_inflection(&imminent_hit, Some("VERA".into()), today, Utc::now()).unwrap();
        let inf_private = DiscoveryTrialInflection {
            nct_id: "NCT07000002".into(),
            sponsor_name: "Stealth Private Bio".into(),
            ticker: None,
            ..inf_public.clone()
        };
        let inf_far = DiscoveryTrialInflection {
            nct_id: "NCT07000003".into(),
            sponsor_name: "Far Biotech".into(),
            ticker: Some("FARB".into()),
            inflection_kind: TrialInflectionKind::PivotalWindow3To12m,
            primary_completion_date: Some(d(2027, 9, 15)),
            ..inf_public.clone()
        };
        let pdufa = crate::domain::discovery::DiscoveryPdufaEvent {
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

        let empty_set = HashSet::new();
        let empty_ids = HashSet::new();
        let empty_map_a = HashMap::new();
        let empty_map_n = HashMap::new();
        let empty_states = HashMap::new();
        let empty_sc = HashMap::new();
        let empty_ipo = HashMap::new();

        let resp = build_discovery_radar(DiscoveryRadarInputs {
            today,
            last_13dg_sync_at: None,
            last_trials_sync_at: None,
            last_pdufa_sync_at: None,
            feed_filter: None,
            window_days: Some(90),
            public_only: true,
            include_hidden: false,
            held_asset_ids: &empty_ids,
            held_tickers: &empty_set,
            watchlist_asset_ids: &empty_ids,
            watchlist_tickers: &empty_set,
            clusters: Vec::new(),
            filings_13dg: Vec::new(),
            trial_inflections: vec![inf_public, inf_private, inf_far],
            pdufa_events: vec![pdufa],
            dislocations: Vec::new(),
            asset_ids_by_ticker: &empty_map_a,
            asset_names_by_ticker: &empty_map_n,
            states_by_key: &empty_states,
            scorecards_by_asset: &empty_sc,
            ipo_status_by_key: &empty_ipo,
        });

        let tickers: Vec<Option<&str>> = resp
            .candidates
            .iter()
            .map(|c| c.ticker.as_deref())
            .collect();
        // Public-only excludes Stealth Private Bio; 90d window excludes Far Biotech (2027-09-15).
        assert_eq!(tickers.len(), 2);
        assert!(tickers.contains(&Some("VERA")));
        assert!(tickers.contains(&Some("AGIO")));
        assert_eq!(resp.counts.trial_inflection, 1);
        assert_eq!(resp.counts.fda_pdufa, 1);
    }
}
