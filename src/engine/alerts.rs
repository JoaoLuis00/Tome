use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveTime, TimeZone, Timelike, Utc,
    Weekday,
};
use chrono_tz::Tz;
use rust_decimal::{Decimal, dec};

use crate::domain::alerts::{
    AlertDeliveryMode as DM, AlertKind as AK, AlertScope::*, AlertSeverity::*, *,
};
use crate::domain::asset::Asset;
use crate::domain::funds::{Fund13fFiling, TrackedFund};
use crate::domain::operational_forensics::{DistressLevel, OperationalConvergenceCluster};
use crate::domain::read_through::SignedReadThroughKind::{self, *};
use crate::domain::research::{
    CatalystImpact as CI, CatalystOutcome as CO, DatePrecision as DP, FilingCategory as FC,
    RunwayStatus as RS, *,
};
use crate::engine::math::{fnv1a64_hex, pick};
use crate::ids::AssetId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlertEvalConfig {
    pub catalyst_lead_days: Vec<i64>,
    pub runway_warning_months: Decimal,
    pub price_spike_held_pct: Decimal,
    pub price_spike_watch_pct: Decimal,
    pub fresh_window_hours: i64,
}

impl Default for AlertEvalConfig {
    fn default() -> Self {
        Self {
            catalyst_lead_days: vec![7, 1],
            runway_warning_months: dec!(12),
            price_spike_held_pct: dec!(10),
            price_spike_watch_pct: dec!(15),
            fresh_window_hours: 48,
        }
    }
}

pub fn parse_lead_days(raw: &str) -> Vec<i64> {
    let mut ds: Vec<i64> = raw
        .split(',')
        .filter_map(|p| p.trim().parse::<i64>().ok())
        .filter(|&d| (0..=365).contains(&d))
        .collect();
    ds.sort_unstable_by_key(|&d| std::cmp::Reverse(d));
    ds.dedup();
    pick(ds.is_empty(), vec![7, 1], ds)
}

pub fn parse_pr_keywords(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn policy_map(policies: &[AlertPolicy]) -> HashMap<AlertKind, AlertPolicy> {
    let mut m: HashMap<_, _> = default_alert_policies()
        .into_iter()
        .map(|p| (p.alert_kind, p))
        .collect();
    for p in policies {
        m.insert(p.alert_kind, p.clone());
    }
    m
}

fn d_rank(m: AlertDeliveryMode) -> u8 {
    match m {
        DM::Off => 0,
        DM::InApp => 1,
        DM::WeeklyDigest => 2,
        DM::InstantPush => 3,
    }
}

pub fn resolve_delivery_mode(
    policies: &HashMap<AlertKind, AlertPolicy>,
    kind: AlertKind,
    scope: AlertScope,
) -> AlertDeliveryMode {
    let Some(p) = policies.get(&kind) else {
        return DM::Off;
    };
    match scope {
        Held => p.held_mode,
        Watchlist => p.watchlist_mode,
        Fund => pick(
            d_rank(p.held_mode) >= d_rank(p.watchlist_mode),
            p.held_mode,
            p.watchlist_mode,
        ),
    }
}

fn mk_a(
    (aid, sc, ts): (AssetId, AlertScope, DateTime<Utc>),
    (k, m, sv): (AlertKind, AlertDeliveryMode, AlertSeverity),
    (dk, ti, bo, tab): (String, String, String, &str),
) -> NewResearchAlert {
    NewResearchAlert {
        asset_id: Some(aid),
        fund_id: None,
        scope: sc,
        dedupe_key: dk,
        kind: k,
        delivery_mode: m,
        severity: sv,
        title: ti,
        body: bo,
        link_target: Some(format!("ticker:{aid}:{tab}")),
        triggered_at: ts,
    }
}

pub fn evaluate_catalyst_alerts(
    asset: &Asset,
    sc: AlertScope,
    cats: &[Catalyst],
    pols: &HashMap<AlertKind, AlertPolicy>,
    cfg: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let base = resolve_delivery_mode(pols, AK::CatalystUpcoming, sc);
    if base == DM::Off || cfg.catalyst_lead_days.is_empty() {
        return Vec::new();
    }
    let (id, tk, nm) = (asset.id(), asset.ticker(), asset.name());
    let (tg, td) = (sc.tag(), now.date_naive());
    let mut leads = cfg.catalyst_lead_days.clone();
    leads.sort_unstable();
    let cx = (id, sc, now);
    let mut out = Vec::new();
    for c in cats
        .iter()
        .filter(|c| c.outcome == CO::Upcoming && c.date_precision == DP::Exact)
    {
        let du = (c.target_date - td).num_days();
        let Some(&bkt) = (du >= 0)
            .then(|| leads.iter().find(|&&l| du <= l))
            .flatten()
        else {
            continue;
        };
        let m = pick(
            sc == Held && du <= 1 && base == DM::WeeklyDigest,
            DM::InstantPush,
            base,
        );
        let sv = if du <= 1 && matches!(c.impact, CI::Binary | CI::High) {
            Critical
        } else {
            pick(du <= 1 || c.impact == CI::Binary, Warning, Info)
        };
        let wh = match du {
            0 => "today".into(),
            1 => "tomorrow (1d)".into(),
            d => format!("in {d}d"),
        };
        let (ct, ci, dl, tdt) = (&c.title, c.impact, &c.date_label, c.target_date);
        let (cid, ss, ms) = (c.id, sc.as_str(), m.as_str());
        let s = (
            format!("catalyst:{cid}:{tdt}:{bkt}d:{ss}:{ms}"),
            format!("{tg} {tk} catalyst {wh}: {ct}"),
            format!("{tk} ({nm}) — {ct} [{ci} impact, target {dl}]"),
            "catalysts",
        );
        out.push(mk_a(cx, (AK::CatalystUpcoming, m, sv), s));
    }
    out
}

pub fn evaluate_press_release_alerts(
    asset: &Asset,
    sc: AlertScope,
    prs: &[PressRelease],
    pols: &HashMap<AlertKind, AlertPolicy>,
    cfg: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let m = resolve_delivery_mode(pols, AK::PressRelease, sc);
    if m == DM::Off {
        return Vec::new();
    }
    let cut = now - Duration::hours(cfg.fresh_window_hours);
    let sv = pick(sc == Held, Critical, Warning);
    let (id, tk, nm) = (asset.id(), asset.ticker(), asset.name());
    let (tg, cx) = (sc.tag(), (id, sc, now));
    prs.iter()
        .filter(|pr| pr.is_material_pr && pr.published_at >= cut)
        .map(|pr| {
            let u = pr
                .url
                .as_ref()
                .map_or_else(String::new, |u| format!("\n{u}"));
            let (g, pt, src) = (&pr.guid, &pr.title, &pr.source);
            let s = (
                format!("pr:{id}:{g}"),
                format!("{tg} {tk} PR: {pt}"),
                format!("{tk} ({nm}) via {src}{u}"),
                "filings",
            );
            mk_a(cx, (AK::PressRelease, m, sv), s)
        })
        .collect()
}

pub fn evaluate_sec_filing_alerts(
    asset: &Asset,
    sc: AlertScope,
    filings: &[SecFiling],
    pols: &HashMap<AlertKind, AlertPolicy>,
    cfg: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let cut = now.date_naive() - Duration::days((cfg.fresh_window_hours / 24).max(1));
    let (id, tk, nm) = (asset.id(), asset.ticker(), asset.name());
    let (tg, cx) = (sc.tag(), (id, sc, now));
    filings
        .iter()
        .filter(|f| f.filing_date >= cut)
        .filter_map(|f| {
            let k = match f.category {
                FC::Material => AK::SecMaterial8K,
                FC::Dilution => AK::SecDilution,
                FC::Financial => AK::SecFinancial,
                FC::Ownership => AK::SecOwnership,
                FC::Other => return None,
            };
            let m = resolve_delivery_mode(pols, k, sc);
            if m == DM::Off {
                return None;
            }
            let sv = match k {
                AK::SecDilution => Critical,
                AK::SecMaterial8K => pick(sc == Held, Critical, Warning),
                _ => Info,
            };
            let desc = f
                .description
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("SEC filing");
            let (acc, ft, fd, url) = (&f.accession_number, &f.form_type, f.filing_date, &f.sec_url);
            let s = (
                format!("sec:{id}:{acc}"),
                format!("{tg} {tk} filed {ft} ({fd})"),
                format!("{tk} ({nm}) — {ft} {desc}\n{url}"),
                "filings",
            );
            Some(mk_a(cx, (k, m, sv), s))
        })
        .collect()
}

pub fn evaluate_trial_shift_alert(
    asset: &Asset,
    sc: AlertScope,
    tr: &ClinicalTrial,
    diff: &TrialDiff,
    pols: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Option<NewResearchAlert> {
    let m = diff
        .has_changes()
        .then(|| resolve_delivery_mode(pols, AK::TrialShift, sc))
        .filter(|&m| m != DM::Off)?;
    let (mut chg, mut sigs) = (Vec::new(), Vec::new());
    let fd = |d: Option<NaiveDate>| d.map_or_else(|| "?".into(), |x| x.to_string());
    if !diff.amendments.is_empty() {
        for a in &diff.amendments {
            let (f, o, n, sm) = (
                &a.field,
                a.old_value.as_deref().unwrap_or(""),
                a.new_value.as_deref().unwrap_or(""),
                &a.summary,
            );
            chg.push(sm.clone());
            sigs.push(format!("{f}|{o}|{n}|{sm}"));
        }
        sigs.sort();
    } else {
        if diff.status_changed {
            let (o, n) = (diff.old_status.as_deref().unwrap_or("?"), &diff.new_status);
            chg.push(format!("status: {o} -> {n}"));
        }
        if diff.primary_completion_changed {
            let (o, n) = (
                fd(diff.old_primary_completion_date),
                fd(diff.new_primary_completion_date),
            );
            chg.push(format!("primary completion: {o} -> {n}"));
        }
    }
    let crit_a = diff
        .amendments
        .iter()
        .any(|a| a.severity == TrialAmendmentSeverity::Critical);
    let sv = pick(diff.status_changed || crit_a, Critical, Warning);
    let (h, ns) = (fnv1a64_hex(&sigs.join("\n")), &diff.new_status);
    let ds = diff
        .new_primary_completion_date
        .map_or_else(|| "none".into(), |d| d.to_string());
    let ao = !diff.status_changed && !diff.primary_completion_changed;
    let suf = if ao {
        format!("amend:{h}")
    } else if sigs.is_empty() {
        format!("{ns}:{ds}")
    } else {
        format!("{ns}:{ds}:{h}")
    };
    let (id, tk, tg) = (asset.id(), asset.ticker(), sc.tag());
    let (tid, nid, bt, td) = (tr.id, &tr.nct_id, &tr.brief_title, now.date_naive());
    let vb = pick(ao, "protocol amended", "updated");
    let s = (
        format!("trial_shift:{tid}:{td}:{suf}"),
        format!("{tg} {tk} trial {nid} {vb}"),
        format!("{bt} — {}", chg.join("; ")),
        "pipeline",
    );
    Some(mk_a((id, sc, now), (AK::TrialShift, m, sv), s))
}

#[derive(Debug, Clone)]
pub struct ClassReadThroughPeer {
    pub asset: Asset,
    pub scope: AlertScope,
    pub shared_targets: Vec<String>,
    pub affected_programs: Vec<String>,
    pub signed_outcome: Option<SignedReadThroughKind>,
    pub attribution_summary: Option<String>,
}

fn s_prio(k: SignedReadThroughKind) -> u8 {
    match k {
        ContagionRisk => 4,
        CompetitiveClearance => 3,
        ValidationTailwind => 2,
        OrthogonalNeutral => 1,
    }
}

fn push_ci(dst: &mut Vec<String>, src: &[String]) {
    for it in src.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if !dst.iter().any(|e| e.eq_ignore_ascii_case(it)) {
            dst.push(it.into());
        }
    }
}

pub fn is_trial_halt_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_uppercase().as_str(),
        "TERMINATED" | "SUSPENDED" | "WITHDRAWN"
    )
}

fn build_rt_alerts(
    (src_a, src_p): (&Asset, Option<&str>),
    peers: &[ClassReadThroughPeer],
    pols: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
    (base_sv, def_sig): (AlertSeverity, SignedReadThroughKind),
    mk_msg: impl Fn(&str, &str, &str, &str, &str, &str, &str) -> (String, String, String),
) -> Vec<NewResearchAlert> {
    let mut merged: Vec<ClassReadThroughPeer> = Vec::new();
    let mut idx_map: HashMap<AssetId, usize> = HashMap::new();
    for p in peers
        .iter()
        .filter(|p| p.asset.id() != src_a.id() && p.scope != Fund)
    {
        let mut ct = Vec::new();
        push_ci(&mut ct, &p.shared_targets);
        if ct.is_empty() {
            continue;
        }
        if let Some(&i) = idx_map.get(&p.asset.id()) {
            let e = &mut merged[i];
            if p.scope == Held {
                e.scope = Held;
            }
            push_ci(&mut e.shared_targets, &ct);
            push_ci(&mut e.affected_programs, &p.affected_programs);
            e.signed_outcome = match (e.signed_outcome, p.signed_outcome) {
                (Some(a), Some(b)) => Some(pick(s_prio(b) > s_prio(a), b, a)),
                (a, b) => a.or(b),
            };
            e.attribution_summary = e
                .attribution_summary
                .take()
                .or_else(|| p.attribution_summary.clone());
        } else {
            let mut cp = Vec::new();
            push_ci(&mut cp, &p.affected_programs);
            idx_map.insert(p.asset.id(), merged.len());
            merged.push(ClassReadThroughPeer {
                shared_targets: ct,
                affected_programs: cp,
                ..p.clone()
            });
        }
    }
    let p_str = src_p
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(String::new, |p| format!(" ({p})"));
    merged
        .into_iter()
        .filter_map(|mut peer| {
            peer.shared_targets.sort();
            peer.affected_programs.sort();
            let m = resolve_delivery_mode(pols, AK::ClassReadThrough, peer.scope);
            if m == DM::Off {
                return None;
            }
            let (ts, tkr, pid) = (
                peer.shared_targets.join(", "),
                peer.asset.ticker(),
                peer.asset.id(),
            );
            let aff = if peer.affected_programs.is_empty() {
                tkr.to_string()
            } else {
                format!("{tkr} ({})", peer.affected_programs.join(", "))
            };
            let sig = peer.signed_outcome.unwrap_or(def_sig);
            let sv = pick(sig == ContagionRisk, base_sv, Info);
            let st = sig.short_label();
            let at_s = peer
                .attribution_summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!(" [{st}]"), |s| format!(" [{st}] {s}"));
            let (dk, ti, bo) = mk_msg(
                &pid.to_string(),
                peer.scope.tag(),
                st,
                &ts,
                &p_str,
                &aff,
                &at_s,
            );
            Some(mk_a(
                (pid, peer.scope, now),
                (AK::ClassReadThrough, m, sv),
                (dk, ti, bo, "pipeline"),
            ))
        })
        .collect()
}

pub fn evaluate_class_read_through_trial_alerts(
    src_a: &Asset,
    src_p: Option<&str>,
    tr: &ClinicalTrial,
    old_st: Option<&str>,
    peers: &[ClassReadThroughPeer],
    pols: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let Some(old) = old_st.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    if !is_trial_halt_status(&tr.overall_status)
        || old.eq_ignore_ascii_case(tr.overall_status.trim())
    {
        return Vec::new();
    }
    let su = tr.overall_status.trim().to_ascii_uppercase();
    let sv = pick(su == "SUSPENDED", Warning, Critical);
    let rsn = tr
        .protocol
        .as_ref()
        .and_then(|p| p.why_stopped.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(String::new, |w| format!(" Reason: {w}."));
    let (tid, td, tk) = (tr.id, now.date_naive(), src_a.ticker());
    let (nid, bt) = (&tr.nct_id, &tr.brief_title);
    build_rt_alerts(
        (src_a, src_p),
        peers,
        pols,
        now,
        (sv, ContagionRisk),
        |pid, sct, st, tgts, pr, aff, at| {
            (
                format!("class_read_through:trial:{tid}:{pid}:{su}:{td}"),
                format!("{sct} Class read-through [{st}] ({tgts}): {tk} trial {nid} {su}"),
                format!(
                    "Peer {tk}{pr} trial {nid} ({bt}) moved to {su}.{rsn} Shares target {tgts} with {aff}.{at}"
                ),
            )
        },
    )
}

pub fn evaluate_class_read_through_catalyst_alerts(
    src_a: &Asset,
    src_p: Option<&str>,
    cat: &Catalyst,
    prev: Option<CatalystOutcome>,
    peers: &[ClassReadThroughPeer],
    pols: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let (is_miss, is_hit) = (
        cat.outcome == CO::Miss && prev != Some(CO::Miss),
        cat.outcome == CO::Hit && prev != Some(CO::Hit),
    );
    if !is_miss && !is_hit {
        return Vec::new();
    }
    let sv = pick(is_hit, Info, pick(cat.impact == CI::Low, Warning, Critical));
    let nts = if cat.outcome_notes.trim().is_empty() {
        String::new()
    } else {
        format!(" Notes: {}", cat.outcome_notes.trim())
    };
    let (def_s, vb, ph) = if is_hit {
        (ValidationTailwind, "hit", "a positive catalyst outcome")
    } else {
        (ContagionRisk, "missed", "a negative catalyst outcome")
    };
    let (cid, co, tk) = (cat.id, cat.outcome.as_str(), src_a.ticker());
    let (ct, dl) = (&cat.title, &cat.date_label);
    build_rt_alerts(
        (src_a, src_p),
        peers,
        pols,
        now,
        (sv, def_s),
        |pid, sct, st, tgts, pr, aff, at| {
            (
                format!("class_read_through:catalyst:{cid}:{pid}:{co}"),
                format!("{sct} Class read-through [{st}] ({tgts}): {tk} {vb} catalyst — {ct}"),
                format!(
                    "Peer {tk}{pr} recorded {ph} ({ct}, {dl}).{nts} Shares target {tgts} with {aff}.{at}"
                ),
            )
        },
    )
}

pub fn evaluate_operational_convergence_alerts(
    asset: &Asset,
    sc: AlertScope,
    clus: &[OperationalConvergenceCluster],
    pols: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let m = resolve_delivery_mode(pols, AK::OperationalConvergence, sc);
    if m == DM::Off {
        return Vec::new();
    }
    let (id, tg, tk) = (asset.id(), sc.tag(), asset.ticker());
    let cx = (id, sc, now);
    clus.iter()
        .map(|c| {
            let sv = pick(c.severity == DistressLevel::High, Critical, Warning);
            let (fp, ct) = (&c.fingerprint, &c.title);
            let s = (
                format!("op_convergence:{id}:{fp}"),
                format!("{tg} Operational distress ({tk}): {ct}"),
                c.summary.clone(),
                "filings",
            );
            mk_a(cx, (AK::OperationalConvergence, m, sv), s)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_price_spike_alert(
    asset: &Asset,
    sc: AlertScope,
    px: Decimal,
    chg: Decimal,
    as_of: DateTime<Utc>,
    pols: &HashMap<AlertKind, AlertPolicy>,
    cfg: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Option<NewResearchAlert> {
    let m = resolve_delivery_mode(pols, AK::PriceSpike, sc);
    let th = pick(
        sc == Held,
        cfg.price_spike_held_pct,
        cfg.price_spike_watch_pct,
    );
    if m == DM::Off
        || now.signed_duration_since(as_of) > Duration::hours(24)
        || th <= Decimal::ZERO
        || chg.abs() < th
    {
        return None;
    }
    let (dir, sign) = pick(chg.is_sign_negative(), ("down", ""), ("up", "+"));
    let sv = pick(sc == Held || chg.abs() >= th * dec!(2), Critical, Warning);
    let (id, tg, tk) = (asset.id(), sc.tag(), asset.ticker());
    let (nm, prx, cur) = (asset.name(), px.round_dp(2), asset.currency());
    let dt = as_of.date_naive();
    let s = (
        format!("price_spike:{id}:{dt}:{dir}"),
        format!("{tg} {tk} price spike: {sign}{chg:.2}%"),
        format!("{tk} ({nm}) moved {sign}{chg:.2}% today to {prx} {cur} (threshold ±{th}%)."),
        "chart",
    );
    Some(mk_a((id, sc, now), (AK::PriceSpike, m, sv), s))
}

pub fn evaluate_low_runway_alert(
    asset: &Asset,
    sc: AlertScope,
    rwy: &RunwaySummary,
    pols: &HashMap<AlertKind, AlertPolicy>,
    cfg: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Option<NewResearchAlert> {
    let mo = (rwy.status == RS::Burning)
        .then_some(rwy.runway_months)?
        .filter(|&m| m < cfg.runway_warning_months)?;
    let m = resolve_delivery_mode(pols, AK::LowRunway, sc);
    if m == DM::Off {
        return None;
    }
    let (id, tg, tk) = (asset.id(), sc.tag(), asset.ticker());
    let (nm, td, th) = (asset.name(), now.date_naive(), cfg.runway_warning_months);
    let sv = pick(mo < dec!(6), Critical, Warning);
    let co = rwy
        .cash_out_date
        .map_or_else(String::new, |d| format!(" (est. cash out {d})"));
    let (yr, mn) = (td.year(), td.month());
    let s = (
        format!("low_runway:{id}:{yr:04}-{mn:02}"),
        format!("{tg} {tk} low runway: {mo:.1} months"),
        format!(
            "{tk} ({nm}) has ~{mo:.1} months of cash runway remaining{co}, below the {th}m warning threshold."
        ),
        "filings",
    );
    Some(mk_a((id, sc, now), (AK::LowRunway, m, sv), s))
}

pub fn evaluate_fund_13f_alert(
    fund: &TrackedFund,
    f: &Fund13fFiling,
    pols: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Option<NewResearchAlert> {
    let m = resolve_delivery_mode(pols, AK::Fund13fUpdate, Fund);
    if m == DM::Off {
        return None;
    }
    let lbl = pick(
        fund.short_name.trim().is_empty(),
        &fund.name,
        &fund.short_name,
    );
    let val = if f.total_value_usd > Decimal::ZERO {
        format!(
            " (reported total ${}M)",
            (f.total_value_usd / dec!(1_000_000)).round_dp(1)
        )
    } else {
        String::new()
    };
    let (fid, fnm, acc) = (fund.id, &fund.name, &f.accession_number);
    let (per, fd, amd) = (
        &f.period_of_report,
        f.filing_date,
        pick(f.is_amendment, " amendment", ""),
    );
    Some(NewResearchAlert {
        asset_id: None,
        fund_id: Some(fid),
        scope: Fund,
        dedupe_key: format!("fund_13f:{fid}:{acc}"),
        kind: AK::Fund13fUpdate,
        delivery_mode: m,
        severity: Info,
        title: format!("[13F] {lbl} filed 13F-HR for {per}"),
        body: format!("{fnm} filed quarterly Form 13F-HR{amd} on {fd}.{val}"),
        link_target: Some(format!("hub:funds:{fid}")),
        triggered_at: now,
    })
}

pub struct DigestAssetInput<'a> {
    pub asset: &'a Asset,
    pub scope: AlertScope,
    pub catalysts: &'a [Catalyst],
    pub runway: Option<&'a RunwaySummary>,
}

pub fn build_weekly_digest(
    assets: &[DigestAssetInput<'_>],
    pending: &[ResearchAlert],
    tickers: &HashMap<AssetId, String>,
    pols: &HashMap<AlertKind, AlertPolicy>,
    rw_mo: Decimal,
    h_days: i64,
    now: DateTime<Utc>,
) -> WeeklyDigest {
    let td = now.date_naive();
    let inc = |k, s| {
        matches!(
            resolve_delivery_mode(pols, k, s),
            DM::WeeklyDigest | DM::InstantPush
        )
    };
    let (mut held, mut watch) = (DigestSection::default(), DigestSection::default());
    let (mut f_upd, mut cov) = (Vec::new(), Vec::new());
    for inp in assets {
        let sc = inp.scope;
        let sec = match sc {
            Held => &mut held,
            Watchlist => &mut watch,
            Fund => continue,
        };
        let (aid, tk, nm) = (
            inp.asset.id(),
            inp.asset.ticker().as_str(),
            inp.asset.name(),
        );
        if inc(AK::CatalystUpcoming, sc) {
            for c in inp.catalysts.iter().filter(|c| c.outcome == CO::Upcoming) {
                let (du, fz) = (
                    (c.target_date - td).num_days(),
                    c.date_precision != DP::Exact,
                );
                if (0..=h_days).contains(&du) || (fz && is_entering_fuzzy(c, td, h_days)) {
                    sec.catalysts.push(DigestCatalystItem {
                        asset_id: aid,
                        ticker: tk.into(),
                        asset_name: nm.into(),
                        scope: sc,
                        title: c.title.clone(),
                        date_label: c.date_label.clone(),
                        target_date: c.target_date,
                        days_until: du,
                        impact: c.impact.to_string(),
                        is_fuzzy_window: fz,
                    });
                }
            }
        }
        if inc(AK::LowRunway, sc)
            && let Some(r) = inp.runway.filter(|r| r.status == RS::Burning)
            && let Some(mo) = r.runway_months.filter(|&m| m < rw_mo)
        {
            sec.low_runway.push(DigestRunwayItem {
                asset_id: aid,
                ticker: tk.into(),
                asset_name: nm.into(),
                scope: sc,
                runway_months: mo,
                cash_out_date: r.cash_out_date,
            });
        }
    }
    for a in pending {
        if matches!(a.kind, AK::CatalystUpcoming | AK::LowRunway)
            && matches!(a.scope, Held | Watchlist)
        {
            cov.push(a.id);
            continue;
        }
        let it = DigestAlertItem {
            alert_id: a.id,
            asset_id: a.asset_id,
            ticker: a.asset_id.and_then(|id| tickers.get(&id).cloned()),
            scope: a.scope,
            kind: a.kind,
            severity: a.severity,
            title: a.title.clone(),
            body: a.body.clone(),
            triggered_at: a.triggered_at,
        };
        match a.scope {
            Held => held.alerts.push(it),
            Watchlist => watch.alerts.push(it),
            Fund => f_upd.push(it),
        }
    }
    for s in [&mut held, &mut watch] {
        s.catalysts.sort_by(|a, b| {
            a.target_date
                .cmp(&b.target_date)
                .then_with(|| a.ticker.cmp(&b.ticker))
        });
        s.low_runway.sort_by(|a, b| {
            a.runway_months
                .cmp(&b.runway_months)
                .then_with(|| a.ticker.cmp(&b.ticker))
        });
        s.alerts
            .sort_by_key(|a| std::cmp::Reverse((a.triggered_at, a.alert_id)));
    }
    f_upd.sort_by_key(|a| std::cmp::Reverse((a.triggered_at, a.alert_id)));
    WeeklyDigest {
        generated_at: now,
        as_of_date: td,
        horizon_days: h_days,
        held,
        watchlist: watch,
        fund_updates: f_upd,
        covered_alert_ids: cov,
    }
}

fn is_entering_fuzzy(cat: &Catalyst, today: NaiveDate, h_days: i64) -> bool {
    let sm = match cat.date_precision {
        DP::Exact | DP::Year => return false,
        DP::Month => cat.target_date.month(),
        DP::Quarter => ((cat.target_date.month() - 1) / 3) * 3 + 1,
        DP::Half => pick(cat.target_date.month() <= 6, 1, 7),
    };
    NaiveDate::from_ymd_opt(cat.target_date.year(), sm, 1).is_some_and(|st| {
        (-7..=h_days).contains(&(st - today).num_days()) && cat.target_date >= today
    })
}

pub fn render_digest_markdown(d: &WeeklyDigest) -> String {
    let mut out = String::new();
    let (as_of, hd) = (d.as_of_date, d.horizon_days);
    let _ = writeln!(out, "# Tome Weekly Research Digest ({as_of}, next {hd}d)\n");
    if d.total_items() == 0 {
        let _ = writeln!(
            out,
            "No upcoming catalysts, low-runway warnings, or queued digest alerts for this window."
        );
        return out;
    }
    let put = |o: &mut String, h: &str, rows: Vec<String>| {
        if !rows.is_empty() {
            let _ = writeln!(o, "{h}");
            for r in rows {
                let _ = writeln!(o, "- {r}");
            }
        }
    };
    for (hdr, sec) in [
        ("## Portfolio Holdings (Priority 1)", &d.held),
        ("## Watchlist (Priority 2)", &d.watchlist),
    ] {
        if !sec.is_empty() {
            let _ = writeln!(out, "{hdr}");
            put(
                &mut out,
                "### Upcoming Catalysts",
                sec.catalysts
                    .iter()
                    .map(|c| {
                        let (tk, ct, im) = (&c.ticker, &c.title, &c.impact);
                        let (dl, du) = (&c.date_label, c.days_until);
                        let tag = pick(
                            c.is_fuzzy_window,
                            format!("window {dl}"),
                            format!("{dl} ({du}d)"),
                        );
                        format!("**{tk}** — {ct} [{tag}, {im}]")
                    })
                    .collect(),
            );
            put(
                &mut out,
                "### Low Cash Runway Warnings",
                sec.low_runway
                    .iter()
                    .map(|r| {
                        let (tk, mo) = (&r.ticker, r.runway_months);
                        let co = r
                            .cash_out_date
                            .map_or_else(String::new, |x| format!(", est. cash out {x}"));
                        format!("**{tk}** — {mo:.1} months remaining{co}")
                    })
                    .collect(),
            );
            put(
                &mut out,
                "### Queued Digest Alerts",
                sec.alerts.iter().map(|a| a.title.clone()).collect(),
            );
            let _ = writeln!(out);
        }
    }
    if !d.fund_updates.is_empty() {
        put(
            &mut out,
            "## Tracked Hedge Funds (13F)",
            d.fund_updates.iter().map(|i| i.title.clone()).collect(),
        );
        let _ = writeln!(out);
    }
    out
}

pub fn parse_weekday(raw: &str) -> Result<Weekday, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mon" | "monday" => Ok(Weekday::Mon),
        "tue" | "tues" | "tuesday" => Ok(Weekday::Tue),
        "wed" | "wednesday" => Ok(Weekday::Wed),
        "thu" | "thur" | "thurs" | "thursday" => Ok(Weekday::Thu),
        "fri" | "friday" => Ok(Weekday::Fri),
        "sat" | "saturday" => Ok(Weekday::Sat),
        "sun" | "sunday" => Ok(Weekday::Sun),
        o => Err(format!("invalid weekday: {o}")),
    }
}

pub fn parse_hh_mm(raw: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(raw.trim(), "%H:%M")
        .map_err(|_| format!("invalid time '{raw}': expected HH:MM (24-hour)"))
}

pub fn parse_timezone(raw: &str) -> Result<Tz, String> {
    raw.trim()
        .parse::<Tz>()
        .map_err(|_| format!("invalid IANA timezone: '{raw}'"))
}

pub fn should_send_weekly_digest(
    now: DateTime<Utc>,
    wd: &str,
    hhmm: &str,
    tzs: &str,
    last_wk: Option<&str>,
) -> Option<String> {
    let (td, tt, tz) = (
        parse_weekday(wd).ok()?,
        parse_hh_mm(hhmm).ok()?,
        parse_timezone(tzs).ok()?,
    );
    let pick_dt = |cand| match tz.from_local_datetime(&cand) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => Some(dt),
        LocalResult::None => None,
    };
    let res = |d: NaiveDate| {
        pick_dt(d.and_time(tt))
            .or_else(|| (1..=180).find_map(|m| pick_dt(d.and_time(tt) + Duration::minutes(m))))
    };
    let loc = now.with_timezone(&tz);
    let ds =
        (loc.weekday().num_days_from_monday() as i64 + 7 - td.num_days_from_monday() as i64) % 7;
    let mut sd = loc.date_naive() - Duration::days(ds);
    let mut sdt = res(sd)?;
    if sdt.with_timezone(&Utc) > now {
        sd -= Duration::days(7);
        sdt = res(sd)?;
    }
    let el = now.signed_duration_since(sdt.with_timezone(&Utc));
    if el < Duration::zero() || el > Duration::hours(48) {
        return None;
    }
    let (iy, iwk) = (sd.iso_week().year(), sd.iso_week().week());
    let iw = format!("{iy:04}-W{iwk:02}");
    (last_wk != Some(iw.as_str())).then_some(iw)
}

pub fn is_weekday_et(now: DateTime<Utc>) -> bool {
    !matches!(
        now.with_timezone(&chrono_tz::America::New_York).weekday(),
        Weekday::Sat | Weekday::Sun
    )
}

pub fn is_sec_filing_window(now: DateTime<Utc>) -> bool {
    let et = now.with_timezone(&chrono_tz::America::New_York);
    !matches!(et.weekday(), Weekday::Sat | Weekday::Sun) && (6..22).contains(&et.time().hour())
}

pub fn most_recently_ended_quarter(today: NaiveDate) -> NaiveDate {
    let y = today.year();
    [
        (y, 12, 31),
        (y, 9, 30),
        (y, 6, 30),
        (y, 3, 31),
        (y - 1, 12, 31),
    ]
    .into_iter()
    .map(|(yr, m, d)| NaiveDate::from_ymd_opt(yr, m, d).unwrap())
    .find(|&q| q < today)
    .unwrap_or_else(|| NaiveDate::from_ymd_opt(y - 1, 12, 31).unwrap())
}

pub fn should_poll_asset_sec(
    sc: AlertScope,
    last: Option<DateTime<Utc>>,
    h_hrs: u64,
    w_hrs: u64,
    now: DateTime<Utc>,
    pols: &HashMap<AlertKind, AlertPolicy>,
) -> bool {
    let sec_k = [
        AK::SecMaterial8K,
        AK::SecDilution,
        AK::SecFinancial,
        AK::SecOwnership,
        AK::LowRunway,
    ];
    if !is_sec_filing_window(now)
        || !sec_k
            .iter()
            .any(|&k| resolve_delivery_mode(pols, k, sc) != DM::Off)
    {
        return false;
    }
    let hrs = match sc {
        Held => h_hrs,
        Watchlist => w_hrs,
        Fund => return false,
    };
    last.is_none_or(|p| now.signed_duration_since(p) >= Duration::hours(hrs as i64))
}

pub fn should_poll_fund_13f(
    latest: Option<NaiveDate>,
    last_chk: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    let tq = most_recently_ended_quarter(
        now.with_timezone(&chrono_tz::America::New_York)
            .date_naive(),
    );
    latest.is_none_or(|p| p < tq)
        && last_chk.is_none_or(|p| now.signed_duration_since(p) >= Duration::hours(24))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_fixtures::{asset, catalyst, trial, utc, ymd};

    fn env() -> (
        Asset,
        DateTime<Utc>,
        HashMap<AlertKind, AlertPolicy>,
        AlertEvalConfig,
    ) {
        (
            asset("VKTX"),
            utc(2026, 8, 13, 12),
            policy_map(&default_alert_policies()),
            AlertEvalConfig::default(),
        )
    }

    #[test]
    fn catalyst_1d_held_promotes_weekly_digest_to_instant_push() {
        let (a, now, ps, cfg) = env();
        let cat = catalyst(a.id(), "Phase 3 topline", ymd(2026, 8, 14));
        let ev = |sc, cs: &[Catalyst], t| evaluate_catalyst_alerts(&a, sc, cs, &ps, &cfg, t);
        let h = ev(Held, std::slice::from_ref(&cat), now);
        assert!(h.len() == 1 && h[0].delivery_mode == DM::InstantPush && h[0].severity == Critical);
        assert!(h[0].dedupe_key.contains(":2026-08-14:1d:held:instant_push"));
        let w = ev(Watchlist, std::slice::from_ref(&cat), now);
        assert!(
            w.len() == 1
                && w[0].delivery_mode == DM::WeeklyDigest
                && h[0].dedupe_key != w[0].dedupe_key
        );
        let rs = Catalyst {
            target_date: ymd(2026, 8, 20),
            ..cat.clone()
        };
        assert!(
            ev(Held, &[rs], utc(2026, 8, 19, 12))
                .iter()
                .any(|x| x.dedupe_key != h[0].dedupe_key)
        );
        let fz = Catalyst {
            date_precision: DP::Quarter,
            date_label: "Q3 2026".into(),
            ..cat
        };
        assert!(ev(Held, &[fz], now).is_empty());
    }

    #[test]
    fn price_spike_respects_scope_policy_and_threshold() {
        let (a, _, ps, cfg) = env();
        let now = utc(2026, 12, 4, 15);
        let ev = |sc, px, chg, ts| evaluate_price_spike_alert(&a, sc, px, chg, ts, &ps, &cfg, now);
        assert!(ev(Held, dec!(50), dec!(9.5), now).is_none());
        let sp = ev(Held, dec!(55), dec!(-12.4), now).unwrap();
        assert!(sp.delivery_mode == DM::InstantPush && sp.dedupe_key.ends_with(":2026-12-04:down"));
        assert!(ev(Held, dec!(55), dec!(-15.0), now - Duration::hours(30)).is_none());
        assert!(ev(Watchlist, dec!(55), dec!(25), now).is_none());
    }

    #[test]
    fn press_release_skips_stale_and_non_material_items() {
        let (a, _, ps, cfg) = env();
        let now = utc(2026, 12, 4, 15);
        let pr = |g: &str, t: &str, u: Option<&str>, h, mat| PressRelease {
            asset_id: a.id(),
            guid: g.into(),
            source: "GlobeNewswire".into(),
            title: t.into(),
            url: u.map(Into::into),
            published_at: now - Duration::hours(h),
            is_material_pr: mat,
            fetched_at: now,
        };
        let prs = vec![
            pr(
                "fresh-mat",
                "FDA Grants Fast Track",
                Some("https://example.com/1"),
                2,
                true,
            ),
            pr("fresh-nonmat", "Appoints VP", None, 1, false),
            pr("stale-mat", "Old FDA News", None, 72, true),
        ];
        let al = evaluate_press_release_alerts(&a, Held, &prs, &ps, &cfg, now);
        assert!(al.len() == 1 && al[0].dedupe_key == format!("pr:{}:fresh-mat", a.id()));
    }

    #[test]
    fn weekly_digest_prioritizes_held_before_watchlist_and_detects_fuzzy_windows() {
        let (ha, _, ps, _) = env();
        let (wa, now) = (asset("CRNX"), utc(2026, 6, 29, 8));
        let q3 = Catalyst {
            catalyst_type: CatalystType::Phase2Readout,
            date_precision: DP::Quarter,
            date_label: "Q3 2026".into(),
            impact: CI::High,
            ..catalyst(ha.id(), "Phase 2 data", ymd(2026, 9, 30))
        };
        let lr = RunwaySummary {
            status: RS::Burning,
            runway_months: Some(dec!(8.3)),
            cash_out_date: Some(ymd(2027, 3, 1)),
            ..RunwaySummary::default()
        };
        let hc = [q3];
        let di = |asset, scope, catalysts, runway| DigestAssetInput {
            asset,
            scope,
            catalysts,
            runway,
        };
        let inp = vec![
            di(&ha, Held, &hc, Some(&lr)),
            di(&wa, Watchlist, &[], Some(&lr)),
        ];
        let pend = ResearchAlert {
            id: crate::ids::ResearchAlertId::new(),
            asset_id: Some(ha.id()),
            fund_id: None,
            scope: Held,
            dedupe_key: "catalyst:dup".into(),
            kind: AK::CatalystUpcoming,
            delivery_mode: DM::WeeklyDigest,
            severity: Info,
            title: "Duplicate".into(),
            body: String::new(),
            link_target: None,
            triggered_at: now,
            read_at: None,
            notified_at: None,
        };
        let bld = |alts, p| build_weekly_digest(&inp, alts, &HashMap::new(), p, dec!(12), 7, now);
        let dg = bld(std::slice::from_ref(&pend), &ps);
        assert!(
            dg.held.catalysts.len() == 1
                && dg.held.low_runway.len() == 1
                && dg.watchlist.low_runway.len() == 1
        );
        assert!(dg.held.alerts.is_empty() && dg.included_alert_ids() == vec![pend.id]);
        let mut custom = ps.clone();
        custom.get_mut(&AK::LowRunway).unwrap().watchlist_mode = DM::Off;
        assert!(bld(&[], &custom).watchlist.low_runway.is_empty());
        let md = render_digest_markdown(&dg);
        assert!(
            md.find("Portfolio Holdings").unwrap() < md.find("Watchlist").unwrap()
                && md.contains("Q3 2026")
        );
    }

    #[test]
    fn should_send_weekly_digest_respects_iana_dst_and_iso_week_dedupe() {
        let bef = Utc.with_ymd_and_hms(2026, 7, 6, 11, 30, 0).unwrap();
        let aft = Utc.with_ymd_and_hms(2026, 7, 6, 12, 5, 0).unwrap();
        let wd = |t, l| should_send_weekly_digest(t, "monday", "08:00", "America/New_York", l);
        assert_eq!(wd(bef, None), None);
        let due = wd(aft, None).unwrap();
        assert!(due == "2026-W28" && wd(aft, Some(&due)).is_none());
        assert_eq!(wd(utc(2026, 7, 7, 14), None), Some("2026-W28".into()));
        assert!(wd(utc(2026, 7, 9, 14), None).is_none());
        assert_eq!(
            should_send_weekly_digest(aft, "monday", "08:00", "Not/A_Zone", None),
            None
        );
    }

    #[test]
    fn sec_filing_window_respects_eastern_business_hours_and_weekends() {
        let mon = utc(2026, 5, 11, 14);
        assert!(is_sec_filing_window(mon) && is_weekday_et(mon));
        assert!(!is_sec_filing_window(
            Utc.with_ymd_and_hms(2026, 5, 11, 8, 30, 0).unwrap()
        ));
        assert!(!is_sec_filing_window(
            Utc.with_ymd_and_hms(2026, 5, 12, 2, 30, 0).unwrap()
        ));
        let sat = utc(2026, 5, 16, 14);
        assert!(!is_sec_filing_window(sat) && !is_weekday_et(sat));
    }

    #[test]
    fn fund_13f_polling_goes_quiet_once_latest_quarter_is_synced() {
        let now = utc(2026, 5, 10, 15);
        assert_eq!(
            most_recently_ended_quarter(ymd(2026, 5, 10)),
            ymd(2026, 3, 31)
        );
        assert_eq!(
            most_recently_ended_quarter(ymd(2026, 1, 5)),
            ymd(2025, 12, 31)
        );
        let q4 = Some(ymd(2025, 12, 31));
        assert!(should_poll_fund_13f(q4, None, now));
        assert!(!should_poll_fund_13f(
            q4,
            Some(now - Duration::hours(6)),
            now
        ));
        assert!(should_poll_fund_13f(
            q4,
            Some(now - Duration::hours(25)),
            now
        ));
        assert!(!should_poll_fund_13f(Some(ymd(2026, 3, 31)), None, now));
    }

    #[test]
    fn asset_sec_polling_respects_policy_scope_and_interval() {
        let (_, _, mut ps, _) = env();
        let now = utc(2026, 5, 11, 15);
        let sp = |sc, h: Option<i64>, hrs: &_| {
            should_poll_asset_sec(sc, h.map(|x| now - Duration::hours(x)), 3, 24, now, hrs)
        };
        assert!(sp(Held, Some(4), &ps) && !sp(Held, Some(2), &ps));
        assert!(!sp(Watchlist, Some(12), &ps) && sp(Watchlist, Some(25), &ps));
        for k in [
            AK::SecMaterial8K,
            AK::SecDilution,
            AK::SecFinancial,
            AK::SecOwnership,
            AK::LowRunway,
        ] {
            if let Some(p) = ps.get_mut(&k) {
                p.held_mode = DM::Off;
            }
        }
        assert!(!sp(Held, None, &ps));
    }

    #[test]
    fn trial_shift_amendment_dedupe_key_is_bounded_and_distinct() {
        let (a, now, ps, _) = env();
        let tr = ClinicalTrial {
            brief_title: "Pivotal Phase 3".into(),
            enrollment: Some(300),
            ..trial(a.id(), "NCT05551234", "Phase 3", "RECRUITING")
        };
        let mk_d = |v: String| TrialDiff {
            trial_id: tr.id,
            nct_id: tr.nct_id.clone(),
            status_changed: false,
            old_status: None,
            new_status: "RECRUITING".into(),
            primary_completion_changed: false,
            old_primary_completion_date: None,
            new_primary_completion_date: None,
            amendments: vec![TrialAmendment {
                kind: TrialAmendmentKind::PrimaryEndpointChanged,
                field: "primary_outcomes".into(),
                old_value: Some("Overall Survival".into()),
                new_value: Some(v),
                severity: TrialAmendmentSeverity::Critical,
                summary: "Primary endpoint(s) amended".into(),
            }],
        };
        let (da, db) = (mk_d("A".repeat(600)), mk_d("B".repeat(600)));
        let ev = |d| evaluate_trial_shift_alert(&a, Held, &tr, d, &ps, now).unwrap();
        let (a1, a2, b) = (ev(&da), ev(&da), ev(&db));
        assert!(
            a1.dedupe_key.len() < 128
                && a1.dedupe_key == a2.dedupe_key
                && a1.dedupe_key != b.dedupe_key
                && a1.severity == Critical
        );
    }

    #[test]
    fn class_read_through_alerts_fire_for_trial_halt_and_catalyst_miss() {
        let (_, now, ps, _) = env();
        let (rival, held) = (asset("RIVL"), asset("MINE"));
        let peer = |sc, tg: &[&str], pr: &[&str]| ClassReadThroughPeer {
            asset: held.clone(),
            scope: sc,
            shared_targets: tg.iter().map(|s| (*s).into()).collect(),
            affected_programs: pr.iter().map(|s| (*s).into()).collect(),
            signed_outcome: None,
            attribution_summary: None,
        };
        let peers = vec![peer(Held, &["KRAS"], &["MINE-101"])];
        let tr = ClinicalTrial {
            brief_title: "Phase 2 KRAS study".into(),
            enrollment: Some(120),
            conditions: vec!["NSCLC".into()],
            interventions: vec!["RIVL-1".into()],
            primary_completion_precision: Some(DP::Exact),
            protocol: Some(TrialProtocolDetails {
                why_stopped: Some("Lack of efficacy at interim".into()),
                ..Default::default()
            }),
            ..trial(rival.id(), "NCT05550001", "PHASE2", "TERMINATED")
        };
        let tev = |st, ps2| {
            evaluate_class_read_through_trial_alerts(&rival, Some("RIVL-1"), &tr, st, ps2, &ps, now)
        };
        let ta = tev(Some("RECRUITING"), &peers);
        assert!(
            ta.len() == 1
                && ta[0].kind == AK::ClassReadThrough
                && ta[0].severity == Critical
                && ta[0].asset_id == Some(held.id())
        );
        assert!(ta[0].title.contains("KRAS") && ta[0].body.contains("Lack of efficacy"));
        assert!(tev(Some("TERMINATED"), &peers).is_empty() && tev(None, &peers).is_empty());

        let cat = Catalyst {
            catalyst_type: CatalystType::default(),
            impact: CI::High,
            outcome: CO::Miss,
            outcome_notes: "Missed PFS primary endpoint".into(),
            ..catalyst(rival.id(), "Phase 2 Topline", now.date_naive())
        };
        let cev = |sp, o, ps2| {
            evaluate_class_read_through_catalyst_alerts(&rival, sp, &cat, o, ps2, &ps, now)
        };
        let ca = cev(Some("RIVL-1"), Some(CO::Upcoming), &peers);
        assert!(
            ca.len() == 1
                && ca[0].kind == AK::ClassReadThrough
                && ca[0].body.contains("Missed PFS primary endpoint")
        );
        assert!(cev(Some("RIVL-1"), Some(CO::Miss), &peers).is_empty());

        let dp = vec![
            peer(Watchlist, &["KRAS", " "], &["MINE-101"]),
            peer(Held, &["EGFR", "KRAS"], &["MINE-202"]),
            peer(Fund, &["BRAF"], &[]),
        ];
        let ma = cev(Some(" "), Some(CO::Upcoming), &dp);
        assert!(
            ma.len() == 1
                && ma[0].scope == Held
                && ma[0].title.contains("EGFR, KRAS")
                && !ma[0].title.contains("BRAF")
        );
        assert!(ma[0].body.contains("MINE-101, MINE-202") && !ma[0].body.contains("()"));
    }
}
