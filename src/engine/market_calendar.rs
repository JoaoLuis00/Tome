use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;

use crate::domain::discovery::{DiscoveryPdufaEvent, DiscoveryTrialInflection};
use crate::domain::market_calendar::{
    DiscoveryConferenceEvent, MarketCatalystCalendarResponse, MarketCatalystCounts,
    MarketCatalystEvent, MarketCatalystFreshness, MarketCatalystScope as Sc,
    MarketCatalystSource as Src, MarketCatalystStage as St, SpecialistBackingSummary,
};
use crate::domain::research::{
    Catalyst, CatalystImpact as CI, CatalystOutcome, CatalystType as CT, DatePrecision,
};
use crate::engine::math::pick;
use crate::ids::{AssetId, CatalystId};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MarketCalendarScopeFilter {
    #[default]
    Market,
    Unheld,
    Tracked,
    Held,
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

#[derive(Debug, Clone, Default)]
pub struct MarketCalendarFilter {
    pub scope: MarketCalendarScopeFilter,
    pub stage: Option<St>,
    pub catalyst_type: Option<CT>,
    pub from_date: Option<NaiveDate>,
    pub to_date: Option<NaiveDate>,
    pub min_specialist_funds: usize,
    pub fund_name: Option<String>,
    pub public_only: bool,
    pub include_resolved: bool,
    pub query: Option<String>,
    pub limit: Option<usize>,
}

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

pub fn stage_for_catalyst_type(ct: CT) -> St {
    match ct {
        CT::Pdufa | CT::AdCom => St::Pdufa,
        CT::Phase3Readout => St::Phase3,
        CT::Phase2Readout => St::Phase2,
        CT::Phase1Readout => St::Phase1,
        CT::Conference => St::Conference,
        _ => St::Corporate,
    }
}

pub fn normalize_issuer_key(name: &str) -> String {
    const SUF: &str = "|incorporated|corporation|therapeutics|pharmaceuticals|biosciences|biopharmaceuticals|biopharma|biotech|pharma|holdings|limited|company|corp|inc|ltd|llc|plc|ag|sa|se|nv|bv|ab|co|";
    let tok: Vec<_> = name
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mut tr = tok.as_slice();
    while tr.len() > 1 && SUF.contains(&format!("|{}|", tr[tr.len() - 1])) {
        tr = &tr[..tr.len() - 1];
    }
    tr.join(" ")
}

fn clean_tk(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase)
}

fn lookup_sp(
    tk: Option<&str>,
    co: &str,
    by_t: &HashMap<String, SpecialistBackingSummary>,
    by_n: &HashMap<String, SpecialistBackingSummary>,
) -> SpecialistBackingSummary {
    let ft = clean_tk(tk).and_then(|t| by_t.get(&t));
    let nm = normalize_issuer_key(co);
    let fnm = (!nm.is_empty()).then(|| by_n.get(&nm)).flatten();
    match (ft, fnm) {
        (Some(a), Some(b)) => {
            let funds: BTreeSet<String> =
                a.fund_names.iter().chain(&b.fund_names).cloned().collect();
            SpecialistBackingSummary {
                fund_count: funds.len(),
                fund_names: funds.into_iter().collect(),
                max_weight_pct: [a.max_weight_pct, b.max_weight_pct]
                    .into_iter()
                    .flatten()
                    .max(),
                has_activist_13d: a.has_activist_13d || b.has_activist_13d,
            }
        }
        (Some(f), None) | (None, Some(f)) => f.clone(),
        (None, None) => SpecialistBackingSummary::default(),
    }
}

fn resolve_ext(
    tk: Option<&str>,
    by_t: &HashMap<String, AssetId>,
    held: &HashSet<AssetId>,
    watch: &HashSet<AssetId>,
) -> (Option<AssetId>, Sc, bool, bool) {
    let Some(id) = clean_tk(tk).and_then(|s| by_t.get(&s).copied()) else {
        return (None, Sc::Market, false, false);
    };
    let (h, w) = (held.contains(&id), watch.contains(&id));
    (
        Some(id),
        if h {
            Sc::Held
        } else if w {
            Sc::Watchlist
        } else {
            Sc::Tracked
        },
        h,
        w,
    )
}

fn same_issuer(at: Option<&str>, an: &str, bt: Option<&str>, bn: &str) -> bool {
    if let (Some(a), Some(b)) = (at, bt) {
        return a.eq_ignore_ascii_case(b);
    }
    let (ak, bk) = (normalize_issuer_key(an), normalize_issuer_key(bn));
    !ak.is_empty() && ak == bk
}

fn fill<T>(d: &mut Option<T>, s: Option<T>) {
    if d.is_none() {
        *d = s;
    }
}

type Meta = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<String>,
);

fn mk_ev(
    id: (
        String,
        Option<String>,
        String,
        Option<AssetId>,
        Option<CatalystId>,
    ),
    sc: (Sc, bool, bool, Src),
    cat: (
        CT,
        St,
        DatePrecision,
        NaiveDate,
        String,
        i64,
        CI,
        CatalystOutcome,
    ),
    meta: Meta,
    src: (Option<String>, Option<String>, Option<String>),
    bk: SpecialistBackingSummary,
) -> MarketCatalystEvent {
    MarketCatalystEvent {
        event_key: id.0,
        ticker: id.1,
        company_name: id.2,
        asset_id: id.3,
        catalyst_id: id.4,
        scope: sc.0,
        is_held: sc.1,
        is_watchlisted: sc.2,
        source: sc.3,
        catalyst_type: cat.0,
        stage: cat.1,
        date_precision: cat.2,
        target_date: cat.3,
        date_label: cat.4,
        days_until: cat.5,
        impact: cat.6,
        outcome: cat.7,
        title: meta.0,
        drug_name: meta.1,
        indication: meta.2,
        conference_name: meta.3,
        presentation_type: meta.4,
        nct_id: meta.5,
        enrollment: meta.6,
        application_type: meta.7,
        source_label: src.0,
        source_url: src.1,
        notes: src.2,
        specialist_fund_count: bk.fund_count,
        specialist_funds: bk.fund_names,
        max_specialist_weight_pct: bk.max_weight_pct,
        has_activist_13d: bk.has_activist_13d,
    }
}

/// Build the unified, deduplicated, specialist-enriched market-wide biotech catalyst calendar.
pub fn build_market_catalyst_calendar(
    inputs: MarketCalendarInputs<'_>,
    filter: &MarketCalendarFilter,
) -> MarketCatalystCalendarResponse {
    let (today, mut merged) = (inputs.today, Vec::new());
    let sp = |t: Option<&str>, co: &str| {
        lookup_sp(
            t,
            co,
            inputs.specialist_by_ticker,
            inputs.specialist_by_name,
        )
    };
    let ext = |t: Option<&str>| {
        resolve_ext(
            t,
            inputs.asset_id_by_ticker,
            inputs.held_asset_ids,
            inputs.watchlisted_asset_ids,
        )
    };

    for it in inputs.tracked_catalysts {
        let c = &it.catalyst;
        if !filter.include_resolved && c.outcome != CatalystOutcome::Upcoming {
            continue;
        }
        let tu = it.ticker.trim().to_ascii_uppercase();
        let sc = if it.is_held {
            Sc::Held
        } else if it.is_watchlisted {
            Sc::Watchlist
        } else {
            Sc::Tracked
        };
        let bk = sp(Some(&tu), &it.company_name);
        let nt = (!c.notes.trim().is_empty()).then(|| c.notes.clone());
        merged.push(mk_ev(
            (
                format!("tracked:{}", c.id),
                Some(tu),
                it.company_name.clone(),
                Some(c.asset_id),
                Some(c.id),
            ),
            (sc, it.is_held, it.is_watchlisted, Src::Tracked),
            (
                c.catalyst_type,
                stage_for_catalyst_type(c.catalyst_type),
                c.date_precision,
                c.target_date,
                c.date_label.clone(),
                (c.target_date - today).num_days(),
                c.impact,
                c.outcome,
            ),
            (
                c.title.clone(),
                it.program_name.clone(),
                None,
                None,
                None,
                it.trial_nct_id.clone(),
                None,
                None,
            ),
            (Some(format!("Tracked ({})", c.source)), None, nt),
            bk,
        ));
    }

    for ev in inputs.pdufa_events {
        if !filter.include_resolved && ev.pdufa_date < today {
            continue;
        }
        let t = clean_tk(ev.ticker.as_deref());
        if let Some(ex) = merged.iter_mut().find(|r| {
            let dc = match (r.drug_name.as_deref(), ev.drug_name.as_deref()) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => true,
            };
            r.stage == St::Pdufa
                && dc
                && (r.target_date - ev.pdufa_date).num_days().abs() <= 14
                && same_issuer(
                    r.ticker.as_deref(),
                    &r.company_name,
                    t.as_deref(),
                    &ev.company_name,
                )
        }) {
            fill(&mut ex.application_type, ev.application_type.clone());
            fill(&mut ex.source_url, ev.source_url.clone());
            fill(&mut ex.drug_name, ev.drug_name.clone());
            continue;
        }
        let ((aid, sc, ih, iw), bk) = (ext(t.as_deref()), sp(t.as_deref(), &ev.company_name));
        merged.push(mk_ev(
            (ev.event_key.clone(), t, ev.company_name.clone(), aid, None),
            (sc, ih, iw, Src::FdaPdufaWire),
            (
                CT::Pdufa,
                St::Pdufa,
                DatePrecision::Exact,
                ev.pdufa_date,
                ev.pdufa_date.to_string(),
                (ev.pdufa_date - today).num_days(),
                CI::Binary,
                CatalystOutcome::Upcoming,
            ),
            (
                ev.headline.clone(),
                ev.drug_name.clone(),
                None,
                None,
                None,
                None,
                None,
                ev.application_type.clone().or_else(|| Some("PDUFA".into())),
            ),
            (Some(ev.source.clone()), ev.source_url.clone(), None),
            bk,
        ));
    }

    for tr in inputs.trial_inflections {
        let Some(pcd) = tr.primary_completion_date else {
            continue;
        };
        if !filter.include_resolved && pcd < today {
            continue;
        }
        let pu = tr.phase.to_ascii_uppercase();
        let (ct, st, imp) = if pu.contains("PHASE3") || pu.contains("PHASE 3") {
            (CT::Phase3Readout, St::Phase3, CI::Binary)
        } else if pu.contains("PHASE2") || pu.contains("PHASE 2") {
            (CT::Phase2Readout, St::Phase2, CI::High)
        } else {
            continue;
        };
        let j2 = |v: &[String]| {
            (!v.is_empty()).then(|| v.iter().take(2).cloned().collect::<Vec<_>>().join(", "))
        };
        let (dn, ind, url) = (
            j2(&tr.interventions),
            j2(&tr.conditions),
            format!("https://clinicaltrials.gov/study/{}", tr.nct_id),
        );
        if let Some(ex) = merged.iter_mut().find(|r| {
            r.nct_id
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(&tr.nct_id))
        }) {
            fill(&mut ex.enrollment, tr.enrollment);
            fill(&mut ex.indication, ind);
            fill(&mut ex.drug_name, dn);
            fill(&mut ex.source_url, Some(url));
            continue;
        }
        let t = clean_tk(tr.ticker.as_deref());
        let ((aid, sc, ih, iw), bk) = (ext(t.as_deref()), sp(t.as_deref(), &tr.sponsor_name));
        let nt = tr
            .allocation
            .as_deref()
            .map(|a| format!("{} · {a}", tr.phase));
        merged.push(mk_ev(
            (
                format!("nct:{}", tr.nct_id.to_ascii_uppercase()),
                t,
                tr.sponsor_name.clone(),
                aid,
                None,
            ),
            (sc, ih, iw, Src::ClinicalTrialsGov),
            (
                ct,
                st,
                DatePrecision::Exact,
                pcd,
                pcd.to_string(),
                (pcd - today).num_days(),
                imp,
                CatalystOutcome::Upcoming,
            ),
            (
                tr.brief_title.clone(),
                dn,
                ind,
                None,
                None,
                Some(tr.nct_id.clone()),
                tr.enrollment,
                None,
            ),
            (Some("ClinicalTrials.gov".into()), Some(url), nt),
            bk,
        ));
    }

    for ev in inputs.conference_events {
        if !filter.include_resolved && ev.event_date < today {
            continue;
        }
        let t = clean_tk(ev.ticker.as_deref());
        if let Some(ex) = merged.iter_mut().find(|r| {
            let cl = ev.conference_name.to_ascii_lowercase();
            let sc_ok = r.conference_name.as_deref().map_or_else(
                || r.title.to_ascii_lowercase().contains(&cl),
                |c| c.eq_ignore_ascii_case(&ev.conference_name),
            );
            r.stage == St::Conference
                && sc_ok
                && (r.target_date - ev.event_date).num_days().abs() <= 14
                && same_issuer(
                    r.ticker.as_deref(),
                    &r.company_name,
                    t.as_deref(),
                    &ev.company_name,
                )
        }) {
            fill(&mut ex.conference_name, Some(ev.conference_name.clone()));
            fill(&mut ex.presentation_type, ev.presentation_type.clone());
            fill(&mut ex.source_url, ev.source_url.clone());
            continue;
        }
        let ((aid, sc, ih, iw), bk) = (ext(t.as_deref()), sp(t.as_deref(), &ev.company_name));
        let imp = pick(
            matches!(
                ev.presentation_type.as_deref(),
                Some("Late-Breaking Oral" | "Plenary" | "Late-Breaking" | "Oral Presentation")
            ),
            CI::High,
            CI::Medium,
        );
        merged.push(mk_ev(
            (ev.event_key.clone(), t, ev.company_name.clone(), aid, None),
            (sc, ih, iw, Src::ConferenceWire),
            (
                CT::Conference,
                St::Conference,
                ev.date_precision,
                ev.event_date,
                ev.date_label.clone(),
                (ev.event_date - today).num_days(),
                imp,
                CatalystOutcome::Upcoming,
            ),
            (
                ev.headline.clone(),
                ev.drug_name.clone(),
                None,
                Some(ev.conference_name.clone()),
                ev.presentation_type.clone(),
                None,
                None,
                None,
            ),
            (Some(ev.source.clone()), ev.source_url.clone(), None),
            bk,
        ));
    }

    let olc = |s: &Option<String>| {
        s.as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_ascii_lowercase)
    };
    let (ql, fl) = (olc(&filter.query), olc(&filter.fund_name));
    use MarketCalendarScopeFilter as SF;
    let base: Vec<_> = merged
        .into_iter()
        .filter(|e| {
            let sc_ok = match filter.scope {
                SF::Market => true,
                SF::Unheld => !e.is_held,
                SF::Tracked => e.asset_id.is_some(),
                SF::Held => e.is_held,
                SF::Watchlist => e.is_watchlisted,
            };
            let dt_ok = filter.from_date.is_none_or(|f| e.target_date >= f)
                && filter.to_date.is_none_or(|t| e.target_date <= t);
            let fn_ok = fl.as_ref().is_none_or(|tf| {
                e.specialist_funds
                    .iter()
                    .any(|f| f.to_ascii_lowercase().contains(tf))
            });
            let q_ok = ql.as_ref().is_none_or(|q| {
                [
                    e.ticker.as_deref(),
                    Some(e.company_name.as_str()),
                    Some(e.title.as_str()),
                    e.drug_name.as_deref(),
                    e.indication.as_deref(),
                    e.conference_name.as_deref(),
                    e.nct_id.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|s| s.to_ascii_lowercase().contains(q))
                    || e.specialist_funds
                        .iter()
                        .any(|f| f.to_ascii_lowercase().contains(q))
            });
            sc_ok && dt_ok && fn_ok && (!filter.public_only || e.ticker.is_some()) && q_ok
        })
        .collect();

    let mut counts = MarketCatalystCounts {
        total: base.len(),
        ..Default::default()
    };
    for e in &base {
        match e.stage {
            St::Pdufa => counts.fda_regulatory += 1,
            St::Phase3 => counts.phase3 += 1,
            St::Phase2 => counts.phase2 += 1,
            St::Phase1 => counts.phase1 += 1,
            St::Conference => counts.conference += 1,
            St::Corporate => counts.corporate += 1,
        }
        match e.scope {
            Sc::Held => counts.held += 1,
            Sc::Watchlist => counts.watchlist += 1,
            Sc::Tracked => counts.tracked += 1,
            Sc::Market => counts.market_only += 1,
        }
        if e.specialist_fund_count > 0 {
            counts.specialist_backed += 1;
        }
    }

    let mut flt: Vec<_> = base
        .into_iter()
        .filter(|e| {
            e.specialist_fund_count >= filter.min_specialist_funds
                && filter.stage.is_none_or(|s| e.stage == s)
                && filter.catalyst_type.is_none_or(|ct| e.catalyst_type == ct)
        })
        .collect();
    let rank = |s: St| match s {
        St::Pdufa => 0,
        St::Phase3 => 1,
        St::Phase2 => 2,
        St::Conference => 3,
        St::Phase1 => 4,
        St::Corporate => 5,
    };
    flt.sort_by(|a, b| {
        a.target_date
            .cmp(&b.target_date)
            .then_with(|| b.specialist_fund_count.cmp(&a.specialist_fund_count))
            .then_with(|| rank(a.stage).cmp(&rank(b.stage)))
            .then_with(|| a.company_name.cmp(&b.company_name))
            .then_with(|| a.event_key.cmp(&b.event_key))
    });
    if let Some(lim) = filter.limit.filter(|&l| l > 0 && flt.len() > l) {
        flt.truncate(lim);
    }
    MarketCatalystCalendarResponse {
        as_of: today,
        events: flt,
        counts,
        freshness: inputs.freshness,
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use rust_decimal::dec;

    use super::*;
    use crate::domain::discovery::TrialInflectionKind::*;
    use crate::engine::test_fixtures::{catalyst, ymd};

    fn tc(
        aid: AssetId,
        ct: CT,
        td: NaiveDate,
        title: &str,
        nct: Option<&str>,
    ) -> TrackedMarketCatalystInput {
        TrackedMarketCatalystInput {
            catalyst: Catalyst {
                catalyst_type: ct,
                date_label: td.to_string(),
                ..catalyst(aid, title, td)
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
        let (today, now, vid) = (ymd(2026, 12, 24), Utc::now(), AssetId::new());
        let tracked = vec![
            tc(vid, CT::Pdufa, ymd(2027, 2, 15), "VK2735 NDA PDUFA", None),
            tc(
                vid,
                CT::Phase3Readout,
                ymd(2027, 4, 10),
                "VANQUISH-1 Phase 3 Readout",
                Some("NCT06000001"),
            ),
        ];
        let pd =
            |k: &str, co_t: (&str, &str), dr: &str, d: NaiveDate, hd_sr_u: (&str, &str, &str)| {
                DiscoveryPdufaEvent {
                    event_key: k.into(),
                    company_name: co_t.0.into(),
                    ticker: Some(co_t.1.into()),
                    drug_name: Some(dr.into()),
                    application_type: Some("NDA".into()),
                    pdufa_date: d,
                    headline: hd_sr_u.0.into(),
                    source: hd_sr_u.1.into(),
                    source_url: Some(hd_sr_u.2.into()),
                    published_at: now,
                    fetched_at: now,
                }
            };
        let pdufas = vec![
            pd(
                "pdufa:viking:2027-02-15",
                ("Viking Therapeutics", "VKTX"),
                "VK2735",
                ymd(2027, 2, 15),
                (
                    "Viking Announces FDA PDUFA Date of February 15, 2027",
                    "GlobeNewswire",
                    "https://example.com/vktx-pdufa",
                ),
            ),
            pd(
                "pdufa:cytokinetics:2027-01-20",
                ("Cytokinetics, Inc.", "CYTK"),
                "aficamten",
                ymd(2027, 1, 20),
                (
                    "Cytokinetics NDA PDUFA Date January 20, 2027",
                    "Business Wire",
                    "https://example.com/cytk",
                ),
            ),
        ];
        let tr = |nct: &str,
                  hd_sp_t: (&str, &str, &str),
                  ph_st: (&str, &str),
                  ik,
                  dr_en: (&str, i64),
                  pcd: NaiveDate| DiscoveryTrialInflection {
            nct_id: nct.into(),
            brief_title: hd_sp_t.0.into(),
            sponsor_name: hd_sp_t.1.into(),
            ticker: Some(hd_sp_t.2.into()),
            phase: ph_st.0.into(),
            overall_status: ph_st.1.into(),
            inflection_kind: ik,
            conditions: vec!["Obesity".into()],
            interventions: vec![dr_en.0.into()],
            enrollment: Some(dr_en.1),
            start_date: None,
            primary_completion_date: Some(pcd),
            allocation: Some("RANDOMIZED".into()),
            fetched_at: now,
        };
        let trials = vec![
            tr(
                "NCT06000001",
                ("VANQUISH-1 Obesity Study", "Viking Therapeutics", "VKTX"),
                ("PHASE3", "ACTIVE_NOT_RECRUITING"),
                PivotalWindow3To12m,
                ("VK2735", 450),
                ymd(2027, 4, 10),
            ),
            tr(
                "NCT06111222",
                (
                    "Phase 2 Study of Oral GLP-1",
                    "Structure Therapeutics",
                    "GPCR",
                ),
                ("PHASE2", "RECRUITING"),
                ImminentReadout0To90d,
                ("GSBR-1290", 220),
                ymd(2027, 3, 1),
            ),
        ];
        let confs = vec![DiscoveryConferenceEvent {
            event_key: "conf:nuvalent:asco:2027-06-02".into(),
            company_name: "Nuvalent".into(),
            ticker: Some("NUVL".into()),
            conference_name: "ASCO".into(),
            presentation_type: Some("Late-Breaking Oral".into()),
            drug_name: Some("zidesamtinib".into()),
            event_date: ymd(2027, 6, 2),
            date_precision: DatePrecision::Exact,
            date_label: "2027-06-02".into(),
            headline: "Nuvalent Announces Late-Breaking Oral at ASCO 2027".into(),
            source: "GlobeNewswire".into(),
            source_url: Some("https://example.com/nuvl".into()),
            published_at: now,
            fetched_at: now,
        }];
        let sp_t = HashMap::from([
            (
                "CYTK".into(),
                SpecialistBackingSummary {
                    fund_count: 2,
                    fund_names: vec!["Baker Bros".into(), "RA Capital".into()],
                    max_weight_pct: Some(dec!(5.2)),
                    has_activist_13d: false,
                },
            ),
            (
                "NUVL".into(),
                SpecialistBackingSummary {
                    fund_count: 1,
                    fund_names: vec!["RA Capital".into()],
                    max_weight_pct: Some(dec!(3.8)),
                    has_activist_13d: true,
                },
            ),
        ]);
        let (a2id, held, en, ew) = (
            HashMap::from([("VKTX".into(), vid)]),
            HashSet::from([vid]),
            HashMap::new(),
            HashSet::new(),
        );
        let mk_in = || MarketCalendarInputs {
            today,
            tracked_catalysts: &tracked,
            pdufa_events: &pdufas,
            trial_inflections: &trials,
            conference_events: &confs,
            specialist_by_ticker: &sp_t,
            specialist_by_name: &en,
            asset_id_by_ticker: &a2id,
            held_asset_ids: &held,
            watchlisted_asset_ids: &ew,
            freshness: MarketCatalystFreshness::default(),
        };

        let cal = build_market_catalyst_calendar(mk_in(), &MarketCalendarFilter::default());
        assert!(
            (
                cal.events.len(),
                cal.counts.total,
                cal.counts.fda_regulatory,
                cal.counts.phase3,
                cal.counts.phase2,
                cal.counts.conference,
                cal.counts.specialist_backed
            ) == (5, 5, 2, 1, 1, 1, 2)
        );
        assert!(
            (
                cal.events[0].ticker.as_deref(),
                cal.events[0].specialist_fund_count
            ) == (Some("CYTK"), 2)
        );
        assert!(
            (
                cal.events[1].ticker.as_deref(),
                cal.events[1].application_type.as_deref(),
                cal.events[1].source_url.as_deref()
            ) == (
                Some("VKTX"),
                Some("NDA"),
                Some("https://example.com/vktx-pdufa")
            )
        );
        assert_eq!(
            cal.events
                .iter()
                .find(|e| e.nct_id.as_deref() == Some("NCT06000001"))
                .unwrap()
                .enrollment,
            Some(450)
        );

        let flt = build_market_catalyst_calendar(
            mk_in(),
            &MarketCalendarFilter {
                scope: MarketCalendarScopeFilter::Unheld,
                to_date: Some(today + chrono::Duration::days(90)),
                min_specialist_funds: 1,
                ..Default::default()
            },
        );
        assert!((flt.events.len(), flt.events[0].ticker.as_deref()) == (1, Some("CYTK")));
    }
}
