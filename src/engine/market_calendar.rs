//! Pure market-wide biotech catalyst calendar synthesis engine.
//!
//! Merges locally tracked catalysts with market-wide FDA PDUFA wire dates,
//! ClinicalTrials.gov Phase 2/3 readouts, and major medical conference
//! presentations, deduplicating overlapping events and enriching every issuer
//! with biotech specialist fund (13F + 13D/13G) backing. Zero I/O.

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;

use crate::domain::discovery::{DiscoveryPdufaEvent, DiscoveryTrialInflection};
use crate::domain::market_calendar::{
    DiscoveryConferenceEvent, MarketCatalystCalendarResponse, MarketCatalystCounts,
    MarketCatalystEvent, MarketCatalystFreshness, MarketCatalystScope, MarketCatalystSource,
    MarketCatalystStage, SpecialistBackingSummary,
};
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision,
};
use crate::ids::AssetId;

/// Scope filter for `build_market_catalyst_calendar`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MarketCalendarScopeFilter {
    /// Full biotech universe: held + watchlist + tracked + unheld market-wide.
    #[default]
    Market,
    /// Market-wide excluding currently held positions.
    Unheld,
    /// Only locally tracked assets (held, watchlisted, or otherwise registered).
    Tracked,
    /// Currently held positions only.
    Held,
    /// Watchlisted assets only.
    Watchlist,
}

impl MarketCalendarScopeFilter {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "all" | "market" | "universe" => Ok(Self::Market),
            "unheld" | "discover" | "external" => Ok(Self::Unheld),
            "tracked" | "portfolio" => Ok(Self::Tracked),
            "held" => Ok(Self::Held),
            "watchlist" | "watch" => Ok(Self::Watchlist),
            other => Err(format!(
                "invalid scope '{other}' (expected market, unheld, tracked, held, or watchlist)"
            )),
        }
    }
}

/// Locally tracked catalyst enriched with asset metadata for merging into the
/// market-wide calendar.
#[derive(Debug, Clone)]
pub struct TrackedMarketCatalystInput {
    pub catalyst: Catalyst,
    pub ticker: String,
    pub company_name: String,
    pub is_held: bool,
    pub is_watchlisted: bool,
    pub program_name: Option<String>,
    pub trial_nct_id: Option<String>,
}

/// Query filters applied to the merged market-wide catalyst calendar.
#[derive(Debug, Clone, Default)]
pub struct MarketCalendarFilter {
    pub scope: MarketCalendarScopeFilter,
    pub stage: Option<MarketCatalystStage>,
    pub catalyst_type: Option<CatalystType>,
    pub from_date: Option<NaiveDate>,
    pub to_date: Option<NaiveDate>,
    pub min_specialist_funds: usize,
    pub fund_name: Option<String>,
    pub public_only: bool,
    pub include_resolved: bool,
    pub query: Option<String>,
    pub limit: Option<usize>,
}

/// All inputs required to synthesize the market-wide biotech catalyst calendar.
pub struct MarketCalendarInputs<'a> {
    pub today: NaiveDate,
    pub tracked_catalysts: &'a [TrackedMarketCatalystInput],
    pub pdufa_events: &'a [DiscoveryPdufaEvent],
    pub trial_inflections: &'a [DiscoveryTrialInflection],
    pub conference_events: &'a [DiscoveryConferenceEvent],
    pub specialist_by_ticker: &'a HashMap<String, SpecialistBackingSummary>,
    pub specialist_by_name: &'a HashMap<String, SpecialistBackingSummary>,
    pub asset_id_by_ticker: &'a HashMap<String, AssetId>,
    pub held_asset_ids: &'a HashSet<AssetId>,
    pub watchlisted_asset_ids: &'a HashSet<AssetId>,
    pub freshness: MarketCatalystFreshness,
}

/// Map a granular `CatalystType` to its coarse `MarketCatalystStage`.
pub fn stage_for_catalyst_type(ct: CatalystType) -> MarketCatalystStage {
    match ct {
        CatalystType::Pdufa | CatalystType::AdCom => MarketCatalystStage::Pdufa,
        CatalystType::Phase3Readout => MarketCatalystStage::Phase3,
        CatalystType::Phase2Readout => MarketCatalystStage::Phase2,
        CatalystType::Phase1Readout => MarketCatalystStage::Phase1,
        CatalystType::Conference => MarketCatalystStage::Conference,
        CatalystType::IndFiling
        | CatalystType::NdaBlaFiling
        | CatalystType::Earnings
        | CatalystType::Financing
        | CatalystType::Other => MarketCatalystStage::Corporate,
    }
}

/// Normalize a company name into an alphanumeric key for issuer matching.
pub fn normalize_issuer_key(name: &str) -> String {
    const SUFFIXES: &[&str] = &[
        "incorporated",
        "corporation",
        "therapeutics",
        "pharmaceuticals",
        "biosciences",
        "biopharmaceuticals",
        "biopharma",
        "biotech",
        "pharma",
        "holdings",
        "limited",
        "company",
        "corp",
        "inc",
        "ltd",
        "llc",
        "plc",
        "ag",
        "sa",
        "se",
        "nv",
        "bv",
        "ab",
        "co",
    ];
    let tokens: Vec<String> = name
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mut trimmed = tokens.as_slice();
    while trimmed.len() > 1 && SUFFIXES.contains(&trimmed[trimmed.len() - 1].as_str()) {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    trimmed.join(" ")
}

fn lookup_specialist(
    ticker: Option<&str>,
    company_name: &str,
    by_ticker: &HashMap<String, SpecialistBackingSummary>,
    by_name: &HashMap<String, SpecialistBackingSummary>,
) -> SpecialistBackingSummary {
    let from_ticker = ticker
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|t| by_ticker.get(&t.to_ascii_uppercase()));
    let norm = normalize_issuer_key(company_name);
    let from_name = (!norm.is_empty()).then(|| by_name.get(&norm)).flatten();

    match (from_ticker, from_name) {
        (Some(a), Some(b)) => {
            let mut funds: BTreeSet<String> = a.fund_names.iter().cloned().collect();
            funds.extend(b.fund_names.iter().cloned());
            let max_weight_pct = match (a.max_weight_pct, b.max_weight_pct) {
                (Some(x), Some(y)) => Some(x.max(y)),
                (Some(x), None) | (None, Some(x)) => Some(x),
                (None, None) => None,
            };
            SpecialistBackingSummary {
                fund_count: funds.len(),
                fund_names: funds.into_iter().collect(),
                max_weight_pct,
                has_activist_13d: a.has_activist_13d || b.has_activist_13d,
            }
        }
        (Some(found), None) | (None, Some(found)) => found.clone(),
        (None, None) => SpecialistBackingSummary::default(),
    }
}

fn resolve_scope_for_external(
    ticker: Option<&str>,
    asset_id_by_ticker: &HashMap<String, AssetId>,
    held_ids: &HashSet<AssetId>,
    watchlisted_ids: &HashSet<AssetId>,
) -> (Option<AssetId>, MarketCatalystScope, bool, bool) {
    let asset_id = ticker
        .map(|t| t.trim().to_ascii_uppercase())
        .and_then(|sym| asset_id_by_ticker.get(&sym).copied());
    match asset_id {
        Some(id) => {
            let is_held = held_ids.contains(&id);
            let is_watch = watchlisted_ids.contains(&id);
            let scope = if is_held {
                MarketCatalystScope::Held
            } else if is_watch {
                MarketCatalystScope::Watchlist
            } else {
                MarketCatalystScope::Tracked
            };
            (Some(id), scope, is_held, is_watch)
        }
        None => (None, MarketCatalystScope::Market, false, false),
    }
}

fn stage_sort_rank(stage: MarketCatalystStage) -> u8 {
    match stage {
        MarketCatalystStage::Pdufa => 0,
        MarketCatalystStage::Phase3 => 1,
        MarketCatalystStage::Phase2 => 2,
        MarketCatalystStage::Conference => 3,
        MarketCatalystStage::Phase1 => 4,
        MarketCatalystStage::Corporate => 5,
    }
}

fn clean_ticker(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_uppercase())
}

fn matches_same_issuer(
    a_ticker: Option<&str>,
    a_name: &str,
    b_ticker: Option<&str>,
    b_name: &str,
) -> bool {
    if let (Some(at), Some(bt)) = (a_ticker, b_ticker) {
        return at.eq_ignore_ascii_case(bt);
    }
    let an = normalize_issuer_key(a_name);
    let bn = normalize_issuer_key(b_name);
    !an.is_empty() && an == bn
}

/// Build the unified, deduplicated, specialist-enriched market-wide biotech
/// catalyst calendar.
pub fn build_market_catalyst_calendar(
    inputs: MarketCalendarInputs<'_>,
    filter: &MarketCalendarFilter,
) -> MarketCatalystCalendarResponse {
    let today = inputs.today;
    let mut merged: Vec<MarketCatalystEvent> = Vec::new();

    // 1. Locally tracked catalysts (held, watchlisted, and registered assets).
    for item in inputs.tracked_catalysts {
        let cat = &item.catalyst;
        if !filter.include_resolved && cat.outcome != CatalystOutcome::Upcoming {
            continue;
        }
        let ticker_upper = item.ticker.trim().to_ascii_uppercase();
        let scope = if item.is_held {
            MarketCatalystScope::Held
        } else if item.is_watchlisted {
            MarketCatalystScope::Watchlist
        } else {
            MarketCatalystScope::Tracked
        };
        let backing = lookup_specialist(
            Some(&ticker_upper),
            &item.company_name,
            inputs.specialist_by_ticker,
            inputs.specialist_by_name,
        );
        let stage = stage_for_catalyst_type(cat.catalyst_type);
        let days_until = (cat.target_date - today).num_days();
        merged.push(MarketCatalystEvent {
            event_key: format!("tracked:{}", cat.id),
            ticker: Some(ticker_upper),
            company_name: item.company_name.clone(),
            asset_id: Some(cat.asset_id),
            catalyst_id: Some(cat.id),
            scope,
            is_held: item.is_held,
            is_watchlisted: item.is_watchlisted,
            source: MarketCatalystSource::Tracked,
            catalyst_type: cat.catalyst_type,
            stage,
            date_precision: cat.date_precision,
            target_date: cat.target_date,
            date_label: cat.date_label.clone(),
            days_until,
            impact: cat.impact,
            outcome: cat.outcome,
            title: cat.title.clone(),
            drug_name: item.program_name.clone(),
            indication: None,
            conference_name: None,
            presentation_type: None,
            nct_id: item.trial_nct_id.clone(),
            enrollment: None,
            application_type: None,
            source_label: Some(format!("Tracked ({})", cat.source)),
            source_url: None,
            notes: (!cat.notes.trim().is_empty()).then(|| cat.notes.clone()),
            specialist_fund_count: backing.fund_count,
            specialist_funds: backing.fund_names,
            max_specialist_weight_pct: backing.max_weight_pct,
            has_activist_13d: backing.has_activist_13d,
        });
    }

    // 2. Market-wide FDA PDUFA wire events.
    for ev in inputs.pdufa_events {
        if !filter.include_resolved && ev.pdufa_date < today {
            continue;
        }
        let ticker = clean_ticker(ev.ticker.as_deref());
        // Deduplicate against already-merged FDA/PDUFA catalysts for the same issuer within ±14d,
        // avoiding false merges if two distinct drug names are explicitly known.
        if let Some(existing) = merged.iter_mut().find(|row| {
            let drugs_compatible = match (row.drug_name.as_deref(), ev.drug_name.as_deref()) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => true,
            };
            row.stage == MarketCatalystStage::Pdufa
                && drugs_compatible
                && (row.target_date - ev.pdufa_date).num_days().abs() <= 14
                && matches_same_issuer(
                    row.ticker.as_deref(),
                    &row.company_name,
                    ticker.as_deref(),
                    &ev.company_name,
                )
        }) {
            if existing.application_type.is_none() {
                existing.application_type = ev.application_type.clone();
            }
            if existing.source_url.is_none() {
                existing.source_url = ev.source_url.clone();
            }
            if existing.drug_name.is_none() {
                existing.drug_name = ev.drug_name.clone();
            }
            continue;
        }

        let (asset_id, scope, is_held, is_watchlisted) = resolve_scope_for_external(
            ticker.as_deref(),
            inputs.asset_id_by_ticker,
            inputs.held_asset_ids,
            inputs.watchlisted_asset_ids,
        );
        let backing = lookup_specialist(
            ticker.as_deref(),
            &ev.company_name,
            inputs.specialist_by_ticker,
            inputs.specialist_by_name,
        );
        let days_until = (ev.pdufa_date - today).num_days();
        merged.push(MarketCatalystEvent {
            event_key: ev.event_key.clone(),
            ticker,
            company_name: ev.company_name.clone(),
            asset_id,
            catalyst_id: None,
            scope,
            is_held,
            is_watchlisted,
            source: MarketCatalystSource::FdaPdufaWire,
            catalyst_type: CatalystType::Pdufa,
            stage: MarketCatalystStage::Pdufa,
            date_precision: DatePrecision::Exact,
            target_date: ev.pdufa_date,
            date_label: ev.pdufa_date.to_string(),
            days_until,
            impact: CatalystImpact::Binary,
            outcome: CatalystOutcome::Upcoming,
            title: ev.headline.clone(),
            drug_name: ev.drug_name.clone(),
            indication: None,
            conference_name: None,
            presentation_type: None,
            nct_id: None,
            enrollment: None,
            application_type: ev.application_type.clone().or_else(|| Some("PDUFA".into())),
            source_label: Some(ev.source.clone()),
            source_url: ev.source_url.clone(),
            notes: None,
            specialist_fund_count: backing.fund_count,
            specialist_funds: backing.fund_names,
            max_specialist_weight_pct: backing.max_weight_pct,
            has_activist_13d: backing.has_activist_13d,
        });
    }

    // 3. Market-wide ClinicalTrials.gov Phase 2/3 readouts.
    for trial in inputs.trial_inflections {
        let Some(pcd) = trial.primary_completion_date else {
            continue;
        };
        if !filter.include_resolved && pcd < today {
            continue;
        }
        let phase_upper = trial.phase.to_ascii_uppercase();
        let (catalyst_type, stage, impact) =
            if phase_upper.contains("PHASE3") || phase_upper.contains("PHASE 3") {
                (
                    CatalystType::Phase3Readout,
                    MarketCatalystStage::Phase3,
                    CatalystImpact::Binary,
                )
            } else if phase_upper.contains("PHASE2") || phase_upper.contains("PHASE 2") {
                (
                    CatalystType::Phase2Readout,
                    MarketCatalystStage::Phase2,
                    CatalystImpact::High,
                )
            } else {
                continue;
            };

        let drug_name = (!trial.interventions.is_empty()).then(|| {
            trial
                .interventions
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        });
        let indication = (!trial.conditions.is_empty()).then(|| {
            trial
                .conditions
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        });
        let ctgov_url = format!("https://clinicaltrials.gov/study/{}", trial.nct_id);

        // Deduplicate against locally tracked catalysts linked to the same NCT ID.
        if let Some(existing) = merged.iter_mut().find(|row| {
            row.nct_id
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(&trial.nct_id))
        }) {
            if existing.enrollment.is_none() {
                existing.enrollment = trial.enrollment;
            }
            if existing.indication.is_none() {
                existing.indication = indication;
            }
            if existing.drug_name.is_none() {
                existing.drug_name = drug_name;
            }
            if existing.source_url.is_none() {
                existing.source_url = Some(ctgov_url);
            }
            continue;
        }

        let ticker = clean_ticker(trial.ticker.as_deref());
        let (asset_id, scope, is_held, is_watchlisted) = resolve_scope_for_external(
            ticker.as_deref(),
            inputs.asset_id_by_ticker,
            inputs.held_asset_ids,
            inputs.watchlisted_asset_ids,
        );
        let backing = lookup_specialist(
            ticker.as_deref(),
            &trial.sponsor_name,
            inputs.specialist_by_ticker,
            inputs.specialist_by_name,
        );
        let days_until = (pcd - today).num_days();
        merged.push(MarketCatalystEvent {
            event_key: format!("nct:{}", trial.nct_id.to_ascii_uppercase()),
            ticker,
            company_name: trial.sponsor_name.clone(),
            asset_id,
            catalyst_id: None,
            scope,
            is_held,
            is_watchlisted,
            source: MarketCatalystSource::ClinicalTrialsGov,
            catalyst_type,
            stage,
            date_precision: DatePrecision::Exact,
            target_date: pcd,
            date_label: pcd.to_string(),
            days_until,
            impact,
            outcome: CatalystOutcome::Upcoming,
            title: trial.brief_title.clone(),
            drug_name,
            indication,
            conference_name: None,
            presentation_type: None,
            nct_id: Some(trial.nct_id.clone()),
            enrollment: trial.enrollment,
            application_type: None,
            source_label: Some("ClinicalTrials.gov".into()),
            source_url: Some(ctgov_url),
            notes: trial
                .allocation
                .as_deref()
                .map(|a| format!("{} · {}", trial.phase, a)),
            specialist_fund_count: backing.fund_count,
            specialist_funds: backing.fund_names,
            max_specialist_weight_pct: backing.max_weight_pct,
            has_activist_13d: backing.has_activist_13d,
        });
    }

    // 4. Market-wide major medical conference presentations.
    for ev in inputs.conference_events {
        if !filter.include_resolved && ev.event_date < today {
            continue;
        }
        let ticker = clean_ticker(ev.ticker.as_deref());
        if let Some(existing) = merged.iter_mut().find(|row| {
            let conf_lower = ev.conference_name.to_ascii_lowercase();
            let same_conference = match row.conference_name.as_deref() {
                Some(existing_conf) => existing_conf.eq_ignore_ascii_case(&ev.conference_name),
                None => row.title.to_ascii_lowercase().contains(&conf_lower),
            };
            row.stage == MarketCatalystStage::Conference
                && same_conference
                && (row.target_date - ev.event_date).num_days().abs() <= 14
                && matches_same_issuer(
                    row.ticker.as_deref(),
                    &row.company_name,
                    ticker.as_deref(),
                    &ev.company_name,
                )
        }) {
            if existing.conference_name.is_none() {
                existing.conference_name = Some(ev.conference_name.clone());
            }
            if existing.presentation_type.is_none() {
                existing.presentation_type = ev.presentation_type.clone();
            }
            if existing.source_url.is_none() {
                existing.source_url = ev.source_url.clone();
            }
            continue;
        }

        let (asset_id, scope, is_held, is_watchlisted) = resolve_scope_for_external(
            ticker.as_deref(),
            inputs.asset_id_by_ticker,
            inputs.held_asset_ids,
            inputs.watchlisted_asset_ids,
        );
        let backing = lookup_specialist(
            ticker.as_deref(),
            &ev.company_name,
            inputs.specialist_by_ticker,
            inputs.specialist_by_name,
        );
        let impact = match ev.presentation_type.as_deref() {
            Some("Late-Breaking Oral" | "Plenary" | "Late-Breaking" | "Oral Presentation") => {
                CatalystImpact::High
            }
            _ => CatalystImpact::Medium,
        };
        let days_until = (ev.event_date - today).num_days();
        merged.push(MarketCatalystEvent {
            event_key: ev.event_key.clone(),
            ticker,
            company_name: ev.company_name.clone(),
            asset_id,
            catalyst_id: None,
            scope,
            is_held,
            is_watchlisted,
            source: MarketCatalystSource::ConferenceWire,
            catalyst_type: CatalystType::Conference,
            stage: MarketCatalystStage::Conference,
            date_precision: ev.date_precision,
            target_date: ev.event_date,
            date_label: ev.date_label.clone(),
            days_until,
            impact,
            outcome: CatalystOutcome::Upcoming,
            title: ev.headline.clone(),
            drug_name: ev.drug_name.clone(),
            indication: None,
            conference_name: Some(ev.conference_name.clone()),
            presentation_type: ev.presentation_type.clone(),
            nct_id: None,
            enrollment: None,
            application_type: None,
            source_label: Some(ev.source.clone()),
            source_url: ev.source_url.clone(),
            notes: None,
            specialist_fund_count: backing.fund_count,
            specialist_funds: backing.fund_names,
            max_specialist_weight_pct: backing.max_weight_pct,
            has_activist_13d: backing.has_activist_13d,
        });
    }

    // 5. Apply filters (scope, date window, specialist backing, public-only, search, stage/type).
    let query_lower = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let fund_lower = filter
        .fund_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    // 5. Apply base universe/window/fund/public/search filters first so KPI ribbon
    // counts reflect all stages & specialist backing within the active window.
    let base_filtered: Vec<MarketCatalystEvent> = merged
        .into_iter()
        .filter(|ev| match filter.scope {
            MarketCalendarScopeFilter::Market => true,
            MarketCalendarScopeFilter::Unheld => !ev.is_held,
            MarketCalendarScopeFilter::Tracked => ev.asset_id.is_some(),
            MarketCalendarScopeFilter::Held => ev.is_held,
            MarketCalendarScopeFilter::Watchlist => ev.is_watchlisted,
        })
        .filter(|ev| {
            if let Some(from) = filter.from_date
                && ev.target_date < from
            {
                return false;
            }
            if let Some(to) = filter.to_date
                && ev.target_date > to
            {
                return false;
            }
            true
        })
        .filter(|ev| {
            let Some(ref target_fund) = fund_lower else {
                return true;
            };
            ev.specialist_funds
                .iter()
                .any(|f| f.to_ascii_lowercase().contains(target_fund))
        })
        .filter(|ev| !filter.public_only || ev.ticker.is_some())
        .filter(|ev| {
            let Some(ref q) = query_lower else {
                return true;
            };
            ev.ticker
                .as_deref()
                .is_some_and(|s| s.to_ascii_lowercase().contains(q))
                || ev.company_name.to_ascii_lowercase().contains(q)
                || ev.title.to_ascii_lowercase().contains(q)
                || ev
                    .drug_name
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(q))
                || ev
                    .indication
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(q))
                || ev
                    .conference_name
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(q))
                || ev
                    .nct_id
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(q))
                || ev
                    .specialist_funds
                    .iter()
                    .any(|f| f.to_ascii_lowercase().contains(q))
        })
        .collect();

    // Compute ribbon counts across all stages in the active scope/timeframe before
    // narrowing by stage, catalyst_type, min_specialist_funds, or limit.
    let mut counts = MarketCatalystCounts {
        total: base_filtered.len(),
        ..Default::default()
    };
    for ev in &base_filtered {
        match ev.stage {
            MarketCatalystStage::Pdufa => counts.fda_regulatory += 1,
            MarketCatalystStage::Phase3 => counts.phase3 += 1,
            MarketCatalystStage::Phase2 => counts.phase2 += 1,
            MarketCatalystStage::Phase1 => counts.phase1 += 1,
            MarketCatalystStage::Conference => counts.conference += 1,
            MarketCatalystStage::Corporate => counts.corporate += 1,
        }
        match ev.scope {
            MarketCatalystScope::Held => counts.held += 1,
            MarketCatalystScope::Watchlist => counts.watchlist += 1,
            MarketCatalystScope::Tracked => counts.tracked += 1,
            MarketCatalystScope::Market => counts.market_only += 1,
        }
        if ev.specialist_fund_count > 0 {
            counts.specialist_backed += 1;
        }
    }

    let mut filtered: Vec<MarketCatalystEvent> = base_filtered
        .into_iter()
        .filter(|ev| ev.specialist_fund_count >= filter.min_specialist_funds)
        .filter(|ev| {
            if let Some(stage) = filter.stage
                && ev.stage != stage
            {
                return false;
            }
            if let Some(ct) = filter.catalyst_type
                && ev.catalyst_type != ct
            {
                return false;
            }
            true
        })
        .collect();

    // Deterministic chronological sort with specialist-conviction & stage tiebreakers.
    filtered.sort_by(|a, b| {
        a.target_date
            .cmp(&b.target_date)
            .then_with(|| b.specialist_fund_count.cmp(&a.specialist_fund_count))
            .then_with(|| stage_sort_rank(a.stage).cmp(&stage_sort_rank(b.stage)))
            .then_with(|| a.company_name.cmp(&b.company_name))
            .then_with(|| a.event_key.cmp(&b.event_key))
    });

    if let Some(lim) = filter.limit
        && lim > 0
        && filtered.len() > lim
    {
        filtered.truncate(lim);
    }

    MarketCatalystCalendarResponse {
        as_of: today,
        events: filtered,
        counts,
        freshness: inputs.freshness,
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::domain::discovery::TrialInflectionKind;
    use crate::ids::CatalystId;

    fn sample_catalyst(
        asset_id: AssetId,
        catalyst_type: CatalystType,
        target_date: NaiveDate,
        title: &str,
        nct: Option<&str>,
    ) -> TrackedMarketCatalystInput {
        let now = Utc::now();
        TrackedMarketCatalystInput {
            catalyst: Catalyst {
                id: CatalystId::new(),
                asset_id,
                program_id: None,
                trial_id: None,
                title: title.to_string(),
                catalyst_type,
                date_precision: DatePrecision::Exact,
                target_date,
                date_label: target_date.to_string(),
                impact: CatalystImpact::Binary,
                outcome: CatalystOutcome::Upcoming,
                outcome_notes: String::new(),
                source: "manual".into(),
                external_id: None,
                notes: String::new(),
                created_at: now,
                updated_at: now,
            },
            ticker: "VKTX".into(),
            company_name: "Viking Therapeutics".into(),
            is_held: true,
            is_watchlisted: false,
            program_name: Some("VK2735".into()),
            trial_nct_id: nct.map(str::to_string),
        }
    }

    #[test]
    fn merges_deduplicates_enriches_and_filters_market_catalyst_calendar() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let now = Utc::now();
        let vktx_id = AssetId::new();

        let tracked = vec![
            sample_catalyst(
                vktx_id,
                CatalystType::Pdufa,
                NaiveDate::from_ymd_opt(2027, 2, 15).unwrap(),
                "VK2735 NDA PDUFA",
                None,
            ),
            sample_catalyst(
                vktx_id,
                CatalystType::Phase3Readout,
                NaiveDate::from_ymd_opt(2027, 4, 10).unwrap(),
                "VANQUISH-1 Phase 3 Readout",
                Some("NCT06000001"),
            ),
        ];

        let pdufas = vec![
            // Duplicate of tracked VKTX PDUFA within ±14d — should merge, not double-count
            DiscoveryPdufaEvent {
                event_key: "pdufa:viking:2027-02-15".into(),
                company_name: "Viking Therapeutics".into(),
                ticker: Some("VKTX".into()),
                drug_name: Some("VK2735".into()),
                application_type: Some("NDA".into()),
                pdufa_date: NaiveDate::from_ymd_opt(2027, 2, 15).unwrap(),
                headline: "Viking Announces FDA PDUFA Date of February 15, 2027".into(),
                source: "GlobeNewswire".into(),
                source_url: Some("https://example.com/vktx-pdufa".into()),
                published_at: now,
                fetched_at: now,
            },
            // Unheld market-wide PDUFA
            DiscoveryPdufaEvent {
                event_key: "pdufa:cytokinetics:2027-01-20".into(),
                company_name: "Cytokinetics, Inc.".into(),
                ticker: Some("CYTK".into()),
                drug_name: Some("aficamten".into()),
                application_type: Some("NDA".into()),
                pdufa_date: NaiveDate::from_ymd_opt(2027, 1, 20).unwrap(),
                headline: "Cytokinetics NDA PDUFA Date January 20, 2027".into(),
                source: "Business Wire".into(),
                source_url: Some("https://example.com/cytk".into()),
                published_at: now,
                fetched_at: now,
            },
        ];

        let trials = vec![
            // Same NCT as tracked VKTX trial — should enrich enrollment without duplicating
            DiscoveryTrialInflection {
                nct_id: "NCT06000001".into(),
                brief_title: "VANQUISH-1 Obesity Study".into(),
                sponsor_name: "Viking Therapeutics".into(),
                ticker: Some("VKTX".into()),
                phase: "PHASE3".into(),
                overall_status: "ACTIVE_NOT_RECRUITING".into(),
                inflection_kind: TrialInflectionKind::PivotalWindow3To12m,
                conditions: vec!["Obesity".into()],
                interventions: vec!["VK2735".into()],
                enrollment: Some(450),
                start_date: None,
                primary_completion_date: NaiveDate::from_ymd_opt(2027, 4, 10),
                allocation: Some("RANDOMIZED".into()),
                fetched_at: now,
            },
            // Unheld Phase 2 trial readout
            DiscoveryTrialInflection {
                nct_id: "NCT06111222".into(),
                brief_title: "Phase 2 Study of Oral GLP-1".into(),
                sponsor_name: "Structure Therapeutics".into(),
                ticker: Some("GPCR".into()),
                phase: "PHASE2".into(),
                overall_status: "RECRUITING".into(),
                inflection_kind: TrialInflectionKind::ImminentReadout0To90d,
                conditions: vec!["Obesity".into()],
                interventions: vec!["GSBR-1290".into()],
                enrollment: Some(220),
                start_date: None,
                primary_completion_date: NaiveDate::from_ymd_opt(2027, 3, 1),
                allocation: Some("RANDOMIZED".into()),
                fetched_at: now,
            },
        ];

        let conferences = vec![DiscoveryConferenceEvent {
            event_key: "conf:nuvalent:asco:2027-06-02".into(),
            company_name: "Nuvalent".into(),
            ticker: Some("NUVL".into()),
            conference_name: "ASCO".into(),
            presentation_type: Some("Late-Breaking Oral".into()),
            drug_name: Some("zidesamtinib".into()),
            event_date: NaiveDate::from_ymd_opt(2027, 6, 2).unwrap(),
            date_precision: DatePrecision::Exact,
            date_label: "2027-06-02".into(),
            headline: "Nuvalent Announces Late-Breaking Oral at ASCO 2027".into(),
            source: "GlobeNewswire".into(),
            source_url: Some("https://example.com/nuvl".into()),
            published_at: now,
            fetched_at: now,
        }];

        let mut specialist_by_ticker = HashMap::new();
        specialist_by_ticker.insert(
            "CYTK".into(),
            SpecialistBackingSummary {
                fund_count: 2,
                fund_names: vec!["Baker Bros".into(), "RA Capital".into()],
                max_weight_pct: Some(dec!(5.2)),
                has_activist_13d: false,
            },
        );
        specialist_by_ticker.insert(
            "NUVL".into(),
            SpecialistBackingSummary {
                fund_count: 1,
                fund_names: vec!["RA Capital".into()],
                max_weight_pct: Some(dec!(3.8)),
                has_activist_13d: true,
            },
        );

        let mut asset_id_by_ticker = HashMap::new();
        asset_id_by_ticker.insert("VKTX".into(), vktx_id);
        let mut held_ids = HashSet::new();
        held_ids.insert(vktx_id);

        let cal = build_market_catalyst_calendar(
            MarketCalendarInputs {
                today,
                tracked_catalysts: &tracked,
                pdufa_events: &pdufas,
                trial_inflections: &trials,
                conference_events: &conferences,
                specialist_by_ticker: &specialist_by_ticker,
                specialist_by_name: &HashMap::new(),
                asset_id_by_ticker: &asset_id_by_ticker,
                held_asset_ids: &held_ids,
                watchlisted_asset_ids: &HashSet::new(),
                freshness: MarketCatalystFreshness::default(),
            },
            &MarketCalendarFilter::default(),
        );

        // 2 tracked + 1 unheld PDUFA + 1 unheld P2 trial + 1 unheld ASCO = 5 (2 duplicates merged)
        assert_eq!(cal.events.len(), 5);
        assert_eq!(cal.counts.total, 5);
        assert_eq!(cal.counts.fda_regulatory, 2);
        assert_eq!(cal.counts.phase3, 1);
        assert_eq!(cal.counts.phase2, 1);
        assert_eq!(cal.counts.conference, 1);
        assert_eq!(cal.counts.specialist_backed, 2);
        // Sorted chronologically: CYTK (Jan 20) -> VKTX PDUFA (Feb 15) -> GPCR (Mar 1) -> VKTX P3 (Apr 10) -> NUVL ASCO (Jun 2)
        assert_eq!(cal.events[0].ticker.as_deref(), Some("CYTK"));
        assert_eq!(cal.events[0].specialist_fund_count, 2);
        assert_eq!(cal.events[1].ticker.as_deref(), Some("VKTX"));
        assert_eq!(cal.events[1].application_type.as_deref(), Some("NDA"));
        assert_eq!(
            cal.events[1].source_url.as_deref(),
            Some("https://example.com/vktx-pdufa")
        );
        // Tracked VKTX P3 enriched with enrollment from CT.gov
        let vktx_p3 = cal
            .events
            .iter()
            .find(|e| e.nct_id.as_deref() == Some("NCT06000001"))
            .unwrap();
        assert_eq!(vktx_p3.enrollment, Some(450));

        // Specialist-backed + unheld + 90-day filter -> only CYTK (Jan 20)
        let filtered = build_market_catalyst_calendar(
            MarketCalendarInputs {
                today,
                tracked_catalysts: &tracked,
                pdufa_events: &pdufas,
                trial_inflections: &trials,
                conference_events: &conferences,
                specialist_by_ticker: &specialist_by_ticker,
                specialist_by_name: &HashMap::new(),
                asset_id_by_ticker: &asset_id_by_ticker,
                held_asset_ids: &held_ids,
                watchlisted_asset_ids: &HashSet::new(),
                freshness: MarketCatalystFreshness::default(),
            },
            &MarketCalendarFilter {
                scope: MarketCalendarScopeFilter::Unheld,
                to_date: Some(today + chrono::Duration::days(90)),
                min_specialist_funds: 1,
                ..Default::default()
            },
        );
        assert_eq!(filtered.events.len(), 1);
        assert_eq!(filtered.events[0].ticker.as_deref(), Some("CYTK"));
    }
}
