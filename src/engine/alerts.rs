//! Pure, zero-I/O alert evaluation, weekly digest assembly, and DST-safe
//! schedule checking for Phase 6E.

use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveTime, TimeZone, Timelike, Utc,
    Weekday,
};
use chrono_tz::Tz;
use rust_decimal::{Decimal, dec};

use crate::domain::alerts::{
    AlertDeliveryMode, AlertKind, AlertPolicy, AlertScope, AlertSeverity, DigestAlertItem,
    DigestCatalystItem, DigestRunwayItem, DigestSection, NewResearchAlert, PressRelease,
    ResearchAlert, WeeklyDigest, default_alert_policies,
};
use crate::domain::asset::Asset;
use crate::domain::funds::{Fund13fFiling, TrackedFund};
use crate::domain::read_through::SignedReadThroughKind;
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, ClinicalTrial, DatePrecision, FilingCategory,
    RunwayStatus, RunwaySummary, SecFiling, TrialAmendmentSeverity, TrialDiff,
};
use crate::ids::AssetId;

/// Tunable thresholds parsed from `app_settings` (or defaults).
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

/// Parse comma-separated catalyst lead days (e.g. `"7,1"` -> `[7, 1]`, sorted desc).
pub fn parse_lead_days(raw: &str) -> Vec<i64> {
    let mut days: Vec<i64> = raw
        .split(',')
        .filter_map(|part| part.trim().parse::<i64>().ok())
        .filter(|&d| (0..=365).contains(&d))
        .collect();
    days.sort_unstable_by_key(|&d| std::cmp::Reverse(d));
    days.dedup();
    if days.is_empty() { vec![7, 1] } else { days }
}

/// Parse comma-separated PR keywords into trimmed non-empty strings.
pub fn parse_pr_keywords(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn policy_map(policies: &[AlertPolicy]) -> HashMap<AlertKind, AlertPolicy> {
    let mut map: HashMap<AlertKind, AlertPolicy> = default_alert_policies()
        .into_iter()
        .map(|p| (p.alert_kind, p))
        .collect();
    for p in policies {
        map.insert(p.alert_kind, p.clone());
    }
    map
}

fn delivery_rank(mode: AlertDeliveryMode) -> u8 {
    match mode {
        AlertDeliveryMode::Off => 0,
        AlertDeliveryMode::InApp => 1,
        AlertDeliveryMode::WeeklyDigest => 2,
        AlertDeliveryMode::InstantPush => 3,
    }
}

fn max_delivery_mode(a: AlertDeliveryMode, b: AlertDeliveryMode) -> AlertDeliveryMode {
    if delivery_rank(a) >= delivery_rank(b) {
        a
    } else {
        b
    }
}

pub fn resolve_delivery_mode(
    policies: &HashMap<AlertKind, AlertPolicy>,
    kind: AlertKind,
    scope: AlertScope,
) -> AlertDeliveryMode {
    let Some(policy) = policies.get(&kind) else {
        return AlertDeliveryMode::Off;
    };
    match scope {
        AlertScope::Held => policy.held_mode,
        AlertScope::Watchlist => policy.watchlist_mode,
        AlertScope::Fund => max_delivery_mode(policy.held_mode, policy.watchlist_mode),
    }
}

/// Evaluate upcoming catalyst countdown alerts for one asset.
pub fn evaluate_catalyst_alerts(
    asset: &Asset,
    scope: AlertScope,
    catalysts: &[Catalyst],
    policies: &HashMap<AlertKind, AlertPolicy>,
    config: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let base_mode = resolve_delivery_mode(policies, AlertKind::CatalystUpcoming, scope);
    if base_mode == AlertDeliveryMode::Off {
        return Vec::new();
    }

    let today = now.date_naive();
    let mut lead_days = config.catalyst_lead_days.clone();
    lead_days.sort_unstable(); // ascending: e.g. [1, 7]
    if lead_days.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for cat in catalysts {
        if cat.outcome != CatalystOutcome::Upcoming {
            continue;
        }
        // Only Exact-date catalysts have meaningful day-countdowns; fuzzy windows
        // (Month/Quarter/Half/Year) are surfaced by the weekly digest window check.
        if cat.date_precision != DatePrecision::Exact {
            continue;
        }
        let days_until = (cat.target_date - today).num_days();
        if days_until < 0 {
            continue;
        }

        // Find tightest configured lead-day bucket that covers `days_until`.
        let Some(&bucket) = lead_days.iter().find(|&&lead| days_until <= lead) else {
            continue;
        };

        // Blueprint rule: Held catalysts <= 1d promote from WeeklyDigest to InstantPush.
        let effective_mode = if scope == AlertScope::Held
            && days_until <= 1
            && base_mode == AlertDeliveryMode::WeeklyDigest
        {
            AlertDeliveryMode::InstantPush
        } else {
            base_mode
        };

        let severity = if days_until <= 1
            && matches!(cat.impact, CatalystImpact::Binary | CatalystImpact::High)
        {
            AlertSeverity::Critical
        } else if days_until <= 1 || matches!(cat.impact, CatalystImpact::Binary) {
            AlertSeverity::Warning
        } else {
            AlertSeverity::Info
        };

        let when = match days_until {
            0 => "today".to_string(),
            1 => "tomorrow (1d)".to_string(),
            d => format!("in {d}d"),
        };

        out.push(NewResearchAlert {
            asset_id: Some(asset.id()),
            fund_id: None,
            scope,
            dedupe_key: format!(
                "catalyst:{}:{}:{}d:{}:{}",
                cat.id,
                cat.target_date,
                bucket,
                scope.as_str(),
                effective_mode.as_str()
            ),
            kind: AlertKind::CatalystUpcoming,
            delivery_mode: effective_mode,
            severity,
            title: format!(
                "{} {} catalyst {when}: {}",
                scope.tag(),
                asset.ticker(),
                cat.title
            ),
            body: format!(
                "{} ({}) — {} [{} impact, target {}]",
                asset.ticker(),
                asset.name(),
                cat.title,
                cat.impact,
                cat.date_label
            ),
            link_target: Some(format!("ticker:{}:catalysts", asset.id())),
            triggered_at: now,
        });
    }

    out
}

/// Evaluate breaking material press-release alerts (filtered to fresh <= `fresh_window_hours`).
pub fn evaluate_press_release_alerts(
    asset: &Asset,
    scope: AlertScope,
    press_releases: &[PressRelease],
    policies: &HashMap<AlertKind, AlertPolicy>,
    config: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let mode = resolve_delivery_mode(policies, AlertKind::PressRelease, scope);
    if mode == AlertDeliveryMode::Off {
        return Vec::new();
    }

    let cutoff = now - Duration::hours(config.fresh_window_hours);
    let mut out = Vec::new();
    for pr in press_releases {
        if !pr.is_material_pr || pr.published_at < cutoff {
            continue;
        }
        let severity = if scope == AlertScope::Held {
            AlertSeverity::Critical
        } else {
            AlertSeverity::Warning
        };
        let mut body = format!("{} ({}) via {}", asset.ticker(), asset.name(), pr.source);
        if let Some(ref url) = pr.url {
            body.push_str(&format!("\n{url}"));
        }
        out.push(NewResearchAlert {
            asset_id: Some(asset.id()),
            fund_id: None,
            scope,
            dedupe_key: format!("pr:{}:{}", asset.id(), pr.guid),
            kind: AlertKind::PressRelease,
            delivery_mode: mode,
            severity,
            title: format!("{} {} PR: {}", scope.tag(), asset.ticker(), pr.title),
            body,
            link_target: Some(format!("ticker:{}:filings", asset.id())),
            triggered_at: now,
        });
    }
    out
}

/// Evaluate fresh SEC filing alerts (`8-K`, dilution `S-3/424B5`, `10-K/Q`, `Form 4/13D/G`).
pub fn evaluate_sec_filing_alerts(
    asset: &Asset,
    scope: AlertScope,
    filings: &[SecFiling],
    policies: &HashMap<AlertKind, AlertPolicy>,
    config: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let fresh_days = (config.fresh_window_hours / 24).max(1);
    let cutoff_date = now.date_naive() - Duration::days(fresh_days);
    let mut out = Vec::new();

    for filing in filings {
        if filing.filing_date < cutoff_date {
            continue;
        }
        let Some(kind) = (match filing.category {
            FilingCategory::Material => Some(AlertKind::SecMaterial8K),
            FilingCategory::Dilution => Some(AlertKind::SecDilution),
            FilingCategory::Financial => Some(AlertKind::SecFinancial),
            FilingCategory::Ownership => Some(AlertKind::SecOwnership),
            FilingCategory::Other => None,
        }) else {
            continue;
        };

        let mode = resolve_delivery_mode(policies, kind, scope);
        if mode == AlertDeliveryMode::Off {
            continue;
        }

        let severity = match kind {
            AlertKind::SecDilution => AlertSeverity::Critical,
            AlertKind::SecMaterial8K if scope == AlertScope::Held => AlertSeverity::Critical,
            AlertKind::SecMaterial8K => AlertSeverity::Warning,
            _ => AlertSeverity::Info,
        };

        let desc = filing
            .description
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("SEC filing");
        out.push(NewResearchAlert {
            asset_id: Some(asset.id()),
            fund_id: None,
            scope,
            dedupe_key: format!("sec:{}:{}", asset.id(), filing.accession_number),
            kind,
            delivery_mode: mode,
            severity,
            title: format!(
                "{} {} filed {} ({})",
                scope.tag(),
                asset.ticker(),
                filing.form_type,
                filing.filing_date
            ),
            body: format!(
                "{} ({}) — {} {}\n{}",
                asset.ticker(),
                asset.name(),
                filing.form_type,
                desc,
                filing.sec_url
            ),
            link_target: Some(format!("ticker:{}:filings", asset.id())),
            triggered_at: now,
        });
    }

    out
}

/// Evaluate a ClinicalTrials.gov status, date, or protocol amendment shift.
pub fn evaluate_trial_shift_alert(
    asset: &Asset,
    scope: AlertScope,
    trial: &ClinicalTrial,
    diff: &TrialDiff,
    policies: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Option<NewResearchAlert> {
    if !diff.has_changes() {
        return None;
    }
    let mode = resolve_delivery_mode(policies, AlertKind::TrialShift, scope);
    if mode == AlertDeliveryMode::Off {
        return None;
    }

    let mut changes = Vec::new();
    let mut amend_sigs = Vec::new();
    if !diff.amendments.is_empty() {
        for amend in &diff.amendments {
            changes.push(amend.summary.clone());
            amend_sigs.push(format!(
                "{}|{}|{}|{}",
                amend.field,
                amend.old_value.as_deref().unwrap_or(""),
                amend.new_value.as_deref().unwrap_or(""),
                amend.summary
            ));
        }
        amend_sigs.sort();
    } else {
        if diff.status_changed {
            changes.push(format!(
                "status: {} -> {}",
                diff.old_status.as_deref().unwrap_or("?"),
                diff.new_status
            ));
        }
        if diff.primary_completion_changed {
            changes.push(format!(
                "primary completion: {} -> {}",
                diff.old_primary_completion_date
                    .map(|d| d.to_string())
                    .unwrap_or_else(|| "?".into()),
                diff.new_primary_completion_date
                    .map(|d| d.to_string())
                    .unwrap_or_else(|| "?".into())
            ));
        }
    }

    let has_critical_amendment = diff
        .amendments
        .iter()
        .any(|a| a.severity == TrialAmendmentSeverity::Critical);
    let severity = if diff.status_changed || has_critical_amendment {
        AlertSeverity::Critical
    } else {
        AlertSeverity::Warning
    };

    let amend_hash = fnv1a64_hex(&amend_sigs.join("\n"));
    let dedupe_suffix = if !diff.status_changed && !diff.primary_completion_changed {
        format!("amend:{amend_hash}")
    } else if amend_sigs.is_empty() {
        format!(
            "{}:{}",
            diff.new_status,
            diff.new_primary_completion_date
                .map(|d| d.to_string())
                .unwrap_or_else(|| "none".into()),
        )
    } else {
        format!(
            "{}:{}:{amend_hash}",
            diff.new_status,
            diff.new_primary_completion_date
                .map(|d| d.to_string())
                .unwrap_or_else(|| "none".into()),
        )
    };

    let verb = if !diff.status_changed && !diff.primary_completion_changed {
        "protocol amended"
    } else {
        "updated"
    };

    Some(NewResearchAlert {
        asset_id: Some(asset.id()),
        fund_id: None,
        scope,
        dedupe_key: format!(
            "trial_shift:{}:{}:{}",
            trial.id,
            now.date_naive(),
            dedupe_suffix
        ),
        kind: AlertKind::TrialShift,
        delivery_mode: mode,
        severity,
        title: format!(
            "{} {} trial {} {}",
            scope.tag(),
            asset.ticker(),
            trial.nct_id,
            verb
        ),
        body: format!("{} — {}", trial.brief_title, changes.join("; ")),
        link_target: Some(format!("ticker:{}:pipeline", asset.id())),
        triggered_at: now,
    })
}

/// Peer asset sharing one or more biological targets with a competitor program
/// that just terminated a trial or missed a catalyst.
#[derive(Debug, Clone)]
pub struct ClassReadThroughPeer {
    pub asset: Asset,
    pub scope: AlertScope,
    pub shared_targets: Vec<String>,
    pub affected_programs: Vec<String>,
    /// Optional signed read-through verdict (Phase 8C: Tailwind / Clearance / Contagion / Orthogonal).
    pub signed_outcome: Option<SignedReadThroughKind>,
    /// Optional single-line attribution rationale attached to the signed read-through.
    pub attribution_summary: Option<String>,
}

fn signed_outcome_priority(kind: SignedReadThroughKind) -> u8 {
    match kind {
        SignedReadThroughKind::ContagionRisk => 4,
        SignedReadThroughKind::CompetitiveClearance => 3,
        SignedReadThroughKind::ValidationTailwind => 2,
        SignedReadThroughKind::OrthogonalNeutral => 1,
    }
}

fn merge_signed_outcomes(
    a: Option<SignedReadThroughKind>,
    b: Option<SignedReadThroughKind>,
) -> Option<SignedReadThroughKind> {
    match (a, b) {
        (Some(x), Some(y)) => {
            if signed_outcome_priority(y) > signed_outcome_priority(x) {
                Some(y)
            } else {
                Some(x)
            }
        }
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

/// Returns true if a ClinicalTrials.gov `overall_status` string represents a
/// negative halt (terminated, suspended, or withdrawn).
pub fn is_trial_halt_status(status: &str) -> bool {
    let norm = status.trim().to_ascii_uppercase();
    matches!(norm.as_str(), "TERMINATED" | "SUSPENDED" | "WITHDRAWN")
}

fn normalize_and_dedupe_peers(
    source_asset_id: AssetId,
    peers: &[ClassReadThroughPeer],
) -> Vec<ClassReadThroughPeer> {
    let mut merged: Vec<ClassReadThroughPeer> = Vec::new();
    let mut index_by_asset: HashMap<AssetId, usize> = HashMap::new();

    for peer in peers {
        if peer.asset.id() == source_asset_id || peer.scope == AlertScope::Fund {
            continue;
        }
        let clean_targets: Vec<String> = peer
            .shared_targets
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if clean_targets.is_empty() {
            continue;
        }
        let clean_programs: Vec<String> = peer
            .affected_programs
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        if let Some(&idx) = index_by_asset.get(&peer.asset.id()) {
            let entry = &mut merged[idx];
            if peer.scope == AlertScope::Held {
                entry.scope = AlertScope::Held;
            }
            for t in clean_targets {
                if !entry
                    .shared_targets
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(&t))
                {
                    entry.shared_targets.push(t);
                }
            }
            for p in clean_programs {
                if !entry
                    .affected_programs
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(&p))
                {
                    entry.affected_programs.push(p);
                }
            }
            entry.signed_outcome = merge_signed_outcomes(entry.signed_outcome, peer.signed_outcome);
            if entry.attribution_summary.is_none() {
                entry.attribution_summary = peer.attribution_summary.clone();
            }
        } else {
            let mut deduped_targets = Vec::new();
            for t in clean_targets {
                if !deduped_targets
                    .iter()
                    .any(|e: &String| e.eq_ignore_ascii_case(&t))
                {
                    deduped_targets.push(t);
                }
            }
            let mut deduped_programs = Vec::new();
            for p in clean_programs {
                if !deduped_programs
                    .iter()
                    .any(|e: &String| e.eq_ignore_ascii_case(&p))
                {
                    deduped_programs.push(p);
                }
            }
            index_by_asset.insert(peer.asset.id(), merged.len());
            merged.push(ClassReadThroughPeer {
                asset: peer.asset.clone(),
                scope: peer.scope,
                shared_targets: deduped_targets,
                affected_programs: deduped_programs,
                signed_outcome: peer.signed_outcome,
                attribution_summary: peer.attribution_summary.clone(),
            });
        }
    }

    for entry in &mut merged {
        entry.shared_targets.sort();
        entry.affected_programs.sort();
    }
    merged
}

/// Evaluate [`AlertKind::ClassReadThrough`] alerts for peer assets sharing a
/// biological target when a competitor trial transitions into `TERMINATED`,
/// `SUSPENDED`, or `WITHDRAWN`.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_class_read_through_trial_alerts(
    source_asset: &Asset,
    source_program_name: Option<&str>,
    source_trial: &ClinicalTrial,
    old_status: Option<&str>,
    peers: &[ClassReadThroughPeer],
    policies: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    if !is_trial_halt_status(&source_trial.overall_status) {
        return Vec::new();
    }
    let Some(old) = old_status.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    if old.eq_ignore_ascii_case(source_trial.overall_status.trim()) {
        return Vec::new();
    }

    let status_upper = source_trial.overall_status.trim().to_ascii_uppercase();
    let severity = if status_upper == "SUSPENDED" {
        AlertSeverity::Warning
    } else {
        AlertSeverity::Critical
    };

    let why_stopped = source_trial
        .protocol
        .as_ref()
        .and_then(|p| p.why_stopped.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let clean_prog_name = source_program_name.map(str::trim).filter(|s| !s.is_empty());
    let deduped_peers = normalize_and_dedupe_peers(source_asset.id(), peers);

    let mut out = Vec::new();
    for peer in &deduped_peers {
        let mode = resolve_delivery_mode(policies, AlertKind::ClassReadThrough, peer.scope);
        if mode == AlertDeliveryMode::Off {
            continue;
        }

        let targets_str = peer.shared_targets.join(", ");
        let prog_str = clean_prog_name
            .map(|p| format!(" ({p})"))
            .unwrap_or_default();
        let affected_str = if peer.affected_programs.is_empty() {
            peer.asset.ticker().to_string()
        } else {
            format!(
                "{} ({})",
                peer.asset.ticker(),
                peer.affected_programs.join(", ")
            )
        };
        let reason_str = why_stopped
            .map(|w| format!(" Reason: {w}."))
            .unwrap_or_default();

        let signed_outcome = peer
            .signed_outcome
            .unwrap_or(SignedReadThroughKind::ContagionRisk);
        let peer_severity = match signed_outcome {
            SignedReadThroughKind::ContagionRisk => severity,
            SignedReadThroughKind::CompetitiveClearance
            | SignedReadThroughKind::ValidationTailwind
            | SignedReadThroughKind::OrthogonalNeutral => AlertSeverity::Info,
        };
        let signed_tag = signed_outcome.short_label();
        let attr_suffix = peer
            .attribution_summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!(" [{signed_tag}] {s}"))
            .unwrap_or_else(|| format!(" [{signed_tag}]"));

        out.push(NewResearchAlert {
            asset_id: Some(peer.asset.id()),
            fund_id: None,
            scope: peer.scope,
            dedupe_key: format!(
                "class_read_through:trial:{}:{}:{}:{}",
                source_trial.id,
                peer.asset.id(),
                status_upper,
                now.date_naive()
            ),
            kind: AlertKind::ClassReadThrough,
            delivery_mode: mode,
            severity: peer_severity,
            title: format!(
                "{} Class read-through [{signed_tag}] ({targets_str}): {} trial {} {}",
                peer.scope.tag(),
                source_asset.ticker(),
                source_trial.nct_id,
                status_upper
            ),
            body: format!(
                "Peer {}{} trial {} ({}) moved to {}.{reason_str} Shares target {targets_str} with {affected_str}.{attr_suffix}",
                source_asset.ticker(),
                prog_str,
                source_trial.nct_id,
                source_trial.brief_title,
                status_upper,
            ),
            link_target: Some(format!("ticker:{}:pipeline", peer.asset.id())),
            triggered_at: now,
        });
    }

    out
}

/// Evaluate [`AlertKind::ClassReadThrough`] alerts for peer assets sharing a
/// biological target when a competitor catalyst transitions to a `Miss` outcome.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_class_read_through_catalyst_alerts(
    source_asset: &Asset,
    source_program_name: Option<&str>,
    catalyst: &Catalyst,
    previous_outcome: Option<CatalystOutcome>,
    peers: &[ClassReadThroughPeer],
    policies: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let is_miss = catalyst.outcome == CatalystOutcome::Miss
        && previous_outcome != Some(CatalystOutcome::Miss);
    let is_hit =
        catalyst.outcome == CatalystOutcome::Hit && previous_outcome != Some(CatalystOutcome::Hit);
    if !is_miss && !is_hit {
        return Vec::new();
    }

    let base_severity = if is_hit {
        AlertSeverity::Info
    } else {
        match catalyst.impact {
            crate::domain::research::CatalystImpact::Low => AlertSeverity::Warning,
            _ => AlertSeverity::Critical,
        }
    };
    let clean_prog_name = source_program_name.map(str::trim).filter(|s| !s.is_empty());
    let deduped_peers = normalize_and_dedupe_peers(source_asset.id(), peers);

    let mut out = Vec::new();
    for peer in &deduped_peers {
        let mode = resolve_delivery_mode(policies, AlertKind::ClassReadThrough, peer.scope);
        if mode == AlertDeliveryMode::Off {
            continue;
        }

        let targets_str = peer.shared_targets.join(", ");
        let prog_str = clean_prog_name
            .map(|p| format!(" ({p})"))
            .unwrap_or_default();
        let affected_str = if peer.affected_programs.is_empty() {
            peer.asset.ticker().to_string()
        } else {
            format!(
                "{} ({})",
                peer.asset.ticker(),
                peer.affected_programs.join(", ")
            )
        };
        let notes_suffix = if catalyst.outcome_notes.trim().is_empty() {
            String::new()
        } else {
            format!(" Notes: {}", catalyst.outcome_notes.trim())
        };

        let signed_outcome = peer.signed_outcome.unwrap_or(if is_hit {
            SignedReadThroughKind::ValidationTailwind
        } else {
            SignedReadThroughKind::ContagionRisk
        });
        let signed_tag = signed_outcome.short_label();
        let peer_severity = match signed_outcome {
            SignedReadThroughKind::ContagionRisk => base_severity,
            SignedReadThroughKind::CompetitiveClearance
            | SignedReadThroughKind::ValidationTailwind
            | SignedReadThroughKind::OrthogonalNeutral => AlertSeverity::Info,
        };
        let event_verb = if is_hit { "hit" } else { "missed" };
        let outcome_phrase = if is_hit {
            "a positive catalyst outcome"
        } else {
            "a negative catalyst outcome"
        };
        let attr_suffix = peer
            .attribution_summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!(" [{signed_tag}] {s}"))
            .unwrap_or_else(|| format!(" [{signed_tag}]"));

        out.push(NewResearchAlert {
            asset_id: Some(peer.asset.id()),
            fund_id: None,
            scope: peer.scope,
            dedupe_key: format!(
                "class_read_through:catalyst:{}:{}:{}",
                catalyst.id,
                peer.asset.id(),
                catalyst.outcome.as_str(),
            ),
            kind: AlertKind::ClassReadThrough,
            delivery_mode: mode,
            severity: peer_severity,
            title: format!(
                "{} Class read-through [{signed_tag}] ({targets_str}): {} {event_verb} catalyst — {}",
                peer.scope.tag(),
                source_asset.ticker(),
                catalyst.title
            ),
            body: format!(
                "Peer {}{} recorded {outcome_phrase} ({}, {}).{notes_suffix} Shares target {targets_str} with {affected_str}.{attr_suffix}",
                source_asset.ticker(),
                prog_str,
                catalyst.title,
                catalyst.date_label,
            ),
            link_target: Some(format!("ticker:{}:pipeline", peer.asset.id())),
            triggered_at: now,
        });
    }

    out
}

/// Evaluate [`AlertKind::OperationalConvergence`] alerts for 120-day multi-source
/// operational distress clusters (deduped by deterministic cluster fingerprint).
pub fn evaluate_operational_convergence_alerts(
    asset: &Asset,
    scope: AlertScope,
    clusters: &[crate::domain::operational_forensics::OperationalConvergenceCluster],
    policies: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Vec<NewResearchAlert> {
    let mode = resolve_delivery_mode(policies, AlertKind::OperationalConvergence, scope);
    if mode == AlertDeliveryMode::Off || clusters.is_empty() {
        return Vec::new();
    }

    clusters
        .iter()
        .map(|cluster| {
            let severity = match cluster.severity {
                crate::domain::operational_forensics::DistressLevel::High => {
                    AlertSeverity::Critical
                }
                crate::domain::operational_forensics::DistressLevel::Medium => {
                    AlertSeverity::Warning
                }
            };
            NewResearchAlert {
                asset_id: Some(asset.id()),
                fund_id: None,
                scope,
                dedupe_key: format!("op_convergence:{}:{}", asset.id(), cluster.fingerprint),
                kind: AlertKind::OperationalConvergence,
                delivery_mode: mode,
                severity,
                title: format!(
                    "{} Operational distress ({}): {}",
                    scope.tag(),
                    asset.ticker(),
                    cluster.title
                ),
                body: cluster.summary.clone(),
                link_target: Some(format!("ticker:{}:filings", asset.id())),
                triggered_at: now,
            }
        })
        .collect()
}

fn fnv1a64_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x00000100000001B3);
    }
    format!("{hash:016x}")
}

/// Evaluate an intraday price spike safety-net alert (`±X%` move).
/// Skips quotes older than 24h and keys deduplication on `quote_as_of`'s trading date
/// so weekend or stale cached quotes never re-fire phantom alerts.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_price_spike_alert(
    asset: &Asset,
    scope: AlertScope,
    price: Decimal,
    day_change_pct: Decimal,
    quote_as_of: DateTime<Utc>,
    policies: &HashMap<AlertKind, AlertPolicy>,
    config: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Option<NewResearchAlert> {
    let mode = resolve_delivery_mode(policies, AlertKind::PriceSpike, scope);
    if mode == AlertDeliveryMode::Off {
        return None;
    }

    if now.signed_duration_since(quote_as_of) > Duration::hours(24) {
        return None;
    }

    let threshold = match scope {
        AlertScope::Held => config.price_spike_held_pct,
        AlertScope::Watchlist | AlertScope::Fund => config.price_spike_watch_pct,
    };
    if threshold <= Decimal::ZERO || day_change_pct.abs() < threshold {
        return None;
    }

    let dir = if day_change_pct.is_sign_negative() {
        "down"
    } else {
        "up"
    };
    let sign = if day_change_pct.is_sign_negative() {
        ""
    } else {
        "+"
    };
    let severity = if scope == AlertScope::Held || day_change_pct.abs() >= threshold * dec!(2) {
        AlertSeverity::Critical
    } else {
        AlertSeverity::Warning
    };

    let quote_date = quote_as_of.date_naive();
    Some(NewResearchAlert {
        asset_id: Some(asset.id()),
        fund_id: None,
        scope,
        dedupe_key: format!("price_spike:{}:{quote_date}:{dir}", asset.id()),
        kind: AlertKind::PriceSpike,
        delivery_mode: mode,
        severity,
        title: format!(
            "{} {} price spike: {sign}{:.2}%",
            scope.tag(),
            asset.ticker(),
            day_change_pct
        ),
        body: format!(
            "{} ({}) moved {sign}{:.2}% today to {} {} (threshold ±{}%).",
            asset.ticker(),
            asset.name(),
            day_change_pct,
            price.round_dp(2),
            asset.currency(),
            threshold
        ),
        link_target: Some(format!("ticker:{}:chart", asset.id())),
        triggered_at: now,
    })
}

/// Evaluate low cash runway warning (`runway_months < threshold`).
pub fn evaluate_low_runway_alert(
    asset: &Asset,
    scope: AlertScope,
    runway: &RunwaySummary,
    policies: &HashMap<AlertKind, AlertPolicy>,
    config: &AlertEvalConfig,
    now: DateTime<Utc>,
) -> Option<NewResearchAlert> {
    if runway.status != RunwayStatus::Burning {
        return None;
    }
    let months = runway.runway_months?;
    if months >= config.runway_warning_months {
        return None;
    }

    let mode = resolve_delivery_mode(policies, AlertKind::LowRunway, scope);
    if mode == AlertDeliveryMode::Off {
        return None;
    }

    let today = now.date_naive();
    let severity = if months < dec!(6) {
        AlertSeverity::Critical
    } else {
        AlertSeverity::Warning
    };

    let cash_out = runway
        .cash_out_date
        .map(|d| format!(" (est. cash out {d})"))
        .unwrap_or_default();

    Some(NewResearchAlert {
        asset_id: Some(asset.id()),
        fund_id: None,
        scope,
        dedupe_key: format!(
            "low_runway:{}:{:04}-{:02}",
            asset.id(),
            today.year(),
            today.month()
        ),
        kind: AlertKind::LowRunway,
        delivery_mode: mode,
        severity,
        title: format!(
            "{} {} low runway: {:.1} months",
            scope.tag(),
            asset.ticker(),
            months
        ),
        body: format!(
            "{} ({}) has ~{:.1} months of cash runway remaining{cash_out}, below the {}m warning threshold.",
            asset.ticker(),
            asset.name(),
            months,
            config.runway_warning_months
        ),
        link_target: Some(format!("ticker:{}:filings", asset.id())),
        triggered_at: now,
    })
}

/// Evaluate a tracked specialist hedge fund quarterly 13F-HR update.
pub fn evaluate_fund_13f_alert(
    fund: &TrackedFund,
    filing: &Fund13fFiling,
    policies: &HashMap<AlertKind, AlertPolicy>,
    now: DateTime<Utc>,
) -> Option<NewResearchAlert> {
    let mode = resolve_delivery_mode(policies, AlertKind::Fund13fUpdate, AlertScope::Fund);
    if mode == AlertDeliveryMode::Off {
        return None;
    }

    let label = if fund.short_name.trim().is_empty() {
        fund.name.as_str()
    } else {
        fund.short_name.as_str()
    };
    let value_str = if filing.total_value_usd > Decimal::ZERO {
        format!(
            " (reported total ${}M)",
            (filing.total_value_usd / dec!(1_000_000)).round_dp(1)
        )
    } else {
        String::new()
    };

    Some(NewResearchAlert {
        asset_id: None,
        fund_id: Some(fund.id),
        scope: AlertScope::Fund,
        dedupe_key: format!("fund_13f:{}:{}", fund.id, filing.accession_number),
        kind: AlertKind::Fund13fUpdate,
        delivery_mode: mode,
        severity: AlertSeverity::Info,
        title: format!("[13F] {label} filed 13F-HR for {}", filing.period_of_report),
        body: format!(
            "{} filed quarterly Form 13F-HR{} on {}.{value_str}",
            fund.name,
            if filing.is_amendment {
                " amendment"
            } else {
                ""
            },
            filing.filing_date
        ),
        link_target: Some(format!("hub:funds:{}", fund.id)),
        triggered_at: now,
    })
}

// ---------------------------------------------------------------------------
// Weekly Digest Builder & Markdown Renderer
// ---------------------------------------------------------------------------

/// Input bundle per asset for building a [`WeeklyDigest`].
pub struct DigestAssetInput<'a> {
    pub asset: &'a Asset,
    pub scope: AlertScope,
    pub catalysts: &'a [Catalyst],
    pub runway: Option<&'a RunwaySummary>,
}

fn policy_includes_digest(
    policies: &HashMap<AlertKind, AlertPolicy>,
    kind: AlertKind,
    scope: AlertScope,
) -> bool {
    matches!(
        resolve_delivery_mode(policies, kind, scope),
        AlertDeliveryMode::WeeklyDigest | AlertDeliveryMode::InstantPush
    )
}

/// Build a prioritized weekly digest: Portfolio Holdings first, Watchlist second, Funds third.
pub fn build_weekly_digest(
    assets: &[DigestAssetInput<'_>],
    pending_digest_alerts: &[ResearchAlert],
    asset_tickers: &HashMap<AssetId, String>,
    policies: &HashMap<AlertKind, AlertPolicy>,
    runway_warning_months: Decimal,
    horizon_days: i64,
    now: DateTime<Utc>,
) -> WeeklyDigest {
    let today = now.date_naive();
    let mut held = DigestSection::default();
    let mut watchlist = DigestSection::default();
    let mut fund_updates = Vec::new();
    let mut covered_alert_ids = Vec::new();

    for input in assets {
        let section = match input.scope {
            AlertScope::Held => &mut held,
            AlertScope::Watchlist => &mut watchlist,
            AlertScope::Fund => continue,
        };

        if policy_includes_digest(policies, AlertKind::CatalystUpcoming, input.scope) {
            for cat in input.catalysts {
                if cat.outcome != CatalystOutcome::Upcoming {
                    continue;
                }
                let days_until = (cat.target_date - today).num_days();
                let is_fuzzy = cat.date_precision != DatePrecision::Exact;
                let in_horizon = days_until >= 0 && days_until <= horizon_days;
                let entering_fuzzy =
                    is_fuzzy && is_newly_entering_fuzzy_window(cat, today, horizon_days);

                if in_horizon || entering_fuzzy {
                    section.catalysts.push(DigestCatalystItem {
                        asset_id: input.asset.id(),
                        ticker: input.asset.ticker().as_str().to_string(),
                        asset_name: input.asset.name().to_string(),
                        scope: input.scope,
                        title: cat.title.clone(),
                        date_label: cat.date_label.clone(),
                        target_date: cat.target_date,
                        days_until,
                        impact: cat.impact.to_string(),
                        is_fuzzy_window: is_fuzzy,
                    });
                }
            }
        }

        if policy_includes_digest(policies, AlertKind::LowRunway, input.scope)
            && let Some(runway) = input.runway
            && runway.status == RunwayStatus::Burning
            && let Some(months) = runway.runway_months
            && months < runway_warning_months
        {
            section.low_runway.push(DigestRunwayItem {
                asset_id: input.asset.id(),
                ticker: input.asset.ticker().as_str().to_string(),
                asset_name: input.asset.name().to_string(),
                scope: input.scope,
                runway_months: months,
                cash_out_date: runway.cash_out_date,
            });
        }
    }

    for alert in pending_digest_alerts {
        // Catalysts and low-runway warnings are already rendered in dedicated live sections;
        // suppress them from `section.alerts` to prevent duplicate entries and double-counting,
        // while keeping their IDs so `included_alert_ids()` marks them notified on delivery.
        if matches!(
            alert.kind,
            AlertKind::CatalystUpcoming | AlertKind::LowRunway
        ) && matches!(alert.scope, AlertScope::Held | AlertScope::Watchlist)
        {
            covered_alert_ids.push(alert.id);
            continue;
        }
        let item = DigestAlertItem {
            alert_id: alert.id,
            asset_id: alert.asset_id,
            ticker: alert
                .asset_id
                .and_then(|id| asset_tickers.get(&id).cloned()),
            scope: alert.scope,
            kind: alert.kind,
            severity: alert.severity,
            title: alert.title.clone(),
            body: alert.body.clone(),
            triggered_at: alert.triggered_at,
        };
        match alert.scope {
            AlertScope::Held => held.alerts.push(item),
            AlertScope::Watchlist => watchlist.alerts.push(item),
            AlertScope::Fund => fund_updates.push(item),
        }
    }

    sort_digest_section(&mut held);
    sort_digest_section(&mut watchlist);
    fund_updates.sort_by_key(|a| std::cmp::Reverse((a.triggered_at, a.alert_id)));

    WeeklyDigest {
        generated_at: now,
        as_of_date: today,
        horizon_days,
        held,
        watchlist,
        fund_updates,
        covered_alert_ids,
    }
}

fn sort_digest_section(section: &mut DigestSection) {
    section.catalysts.sort_by(|a, b| {
        a.target_date
            .cmp(&b.target_date)
            .then_with(|| a.ticker.cmp(&b.ticker))
    });
    section.low_runway.sort_by(|a, b| {
        a.runway_months
            .cmp(&b.runway_months)
            .then_with(|| a.ticker.cmp(&b.ticker))
    });
    section
        .alerts
        .sort_by_key(|a| std::cmp::Reverse((a.triggered_at, a.alert_id)));
}

/// Returns true if a fuzzy-date catalyst (`Month`/`Quarter`/`Half`) has its window
/// beginning within `[today - 7d, today + horizon_days]`.
fn is_newly_entering_fuzzy_window(cat: &Catalyst, today: NaiveDate, horizon_days: i64) -> bool {
    let window_start = match cat.date_precision {
        DatePrecision::Exact | DatePrecision::Year => return false,
        DatePrecision::Month => {
            NaiveDate::from_ymd_opt(cat.target_date.year(), cat.target_date.month(), 1)
        }
        DatePrecision::Quarter => {
            let start_month = ((cat.target_date.month() - 1) / 3) * 3 + 1;
            NaiveDate::from_ymd_opt(cat.target_date.year(), start_month, 1)
        }
        DatePrecision::Half => {
            let start_month = if cat.target_date.month() <= 6 { 1 } else { 7 };
            NaiveDate::from_ymd_opt(cat.target_date.year(), start_month, 1)
        }
    };

    let Some(start) = window_start else {
        return false;
    };
    let delta = (start - today).num_days();
    (-7..=horizon_days).contains(&delta) && cat.target_date >= today
}

/// Render a [`WeeklyDigest`] into crisp Markdown suitable for CLI output and push notifications.
pub fn render_digest_markdown(digest: &WeeklyDigest) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Tome Weekly Research Digest ({}, next {}d)",
        digest.as_of_date, digest.horizon_days
    );
    let _ = writeln!(out);

    if digest.total_items() == 0 {
        let _ = writeln!(
            out,
            "No upcoming catalysts, low-runway warnings, or queued digest alerts for this window."
        );
        return out;
    }

    if !digest.held.is_empty() {
        let _ = writeln!(out, "## Portfolio Holdings (Priority 1)");
        render_section_md(&mut out, &digest.held);
    }

    if !digest.watchlist.is_empty() {
        let _ = writeln!(out, "## Watchlist (Priority 2)");
        render_section_md(&mut out, &digest.watchlist);
    }

    if !digest.fund_updates.is_empty() {
        let _ = writeln!(out, "## Tracked Hedge Funds (13F)");
        for item in &digest.fund_updates {
            let _ = writeln!(out, "- {}", item.title);
        }
        let _ = writeln!(out);
    }

    out
}

fn render_section_md(out: &mut String, section: &DigestSection) {
    if !section.catalysts.is_empty() {
        let _ = writeln!(out, "### Upcoming Catalysts");
        for c in &section.catalysts {
            let tag = if c.is_fuzzy_window {
                format!("window {}", c.date_label)
            } else {
                format!("{} ({}d)", c.date_label, c.days_until)
            };
            let _ = writeln!(
                out,
                "- **{}** — {} [{}, {}]",
                c.ticker, c.title, tag, c.impact
            );
        }
    }
    if !section.low_runway.is_empty() {
        let _ = writeln!(out, "### Low Cash Runway Warnings");
        for r in &section.low_runway {
            let cash_out = r
                .cash_out_date
                .map(|d| format!(", est. cash out {d}"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "- **{}** — {:.1} months remaining{cash_out}",
                r.ticker, r.runway_months
            );
        }
    }
    if !section.alerts.is_empty() {
        let _ = writeln!(out, "### Queued Digest Alerts");
        for a in &section.alerts {
            let _ = writeln!(out, "- {}", a.title);
        }
    }
    let _ = writeln!(out);
}

// ---------------------------------------------------------------------------
// DST-Safe Weekly Digest Scheduler Helper
// ---------------------------------------------------------------------------

/// Parse a weekday name (`"monday"`, `"mon"`, etc.).
pub fn parse_weekday(raw: &str) -> Result<Weekday, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mon" | "monday" => Ok(Weekday::Mon),
        "tue" | "tues" | "tuesday" => Ok(Weekday::Tue),
        "wed" | "wednesday" => Ok(Weekday::Wed),
        "thu" | "thur" | "thurs" | "thursday" => Ok(Weekday::Thu),
        "fri" | "friday" => Ok(Weekday::Fri),
        "sat" | "saturday" => Ok(Weekday::Sat),
        "sun" | "sunday" => Ok(Weekday::Sun),
        other => Err(format!("invalid weekday: {other}")),
    }
}

/// Parse `"HH:MM"` 24-hour local time.
pub fn parse_hh_mm(raw: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(raw.trim(), "%H:%M")
        .map_err(|_| format!("invalid time '{raw}': expected HH:MM (24-hour)"))
}

/// Parse an IANA timezone string (e.g. `"Europe/Lisbon"`, `"America/New_York"`, `"UTC"`).
pub fn parse_timezone(raw: &str) -> Result<Tz, String> {
    raw.trim()
        .parse::<Tz>()
        .map_err(|_| format!("invalid IANA timezone: '{raw}'"))
}

/// Resolve a local date+time in an IANA timezone safely across DST transitions.
/// Ambiguous fall-back times use the earliest instant; nonexistent spring-forward
/// times advance to the first valid instant after the gap.
fn resolve_local_datetime(tz: Tz, date: NaiveDate, time: NaiveTime) -> Option<DateTime<Tz>> {
    let naive = date.and_time(time);
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt),
        LocalResult::Ambiguous(earliest, _) => Some(earliest),
        LocalResult::None => {
            for mins in 1..=180 {
                let candidate = naive + Duration::minutes(mins);
                match tz.from_local_datetime(&candidate) {
                    LocalResult::Single(dt) => return Some(dt),
                    LocalResult::Ambiguous(earliest, _) => return Some(earliest),
                    LocalResult::None => continue,
                }
            }
            None
        }
    }
}

/// Returns `Some("YYYY-Www")` if the weekly digest is due now in the configured
/// IANA timezone (including a 48-hour DST-safe catch-up window if the host was
/// offline on the scheduled weekday) and has not yet been sent for that ISO week.
pub fn should_send_weekly_digest(
    now_utc: DateTime<Utc>,
    weekday_str: &str,
    time_hh_mm: &str,
    tz_str: &str,
    last_sent_iso_week: Option<&str>,
) -> Option<String> {
    let target_day = parse_weekday(weekday_str).ok()?;
    let target_time = parse_hh_mm(time_hh_mm).ok()?;
    let tz = parse_timezone(tz_str).ok()?;

    let local = now_utc.with_timezone(&tz);
    let days_since = (local.weekday().num_days_from_monday() as i64 + 7
        - target_day.num_days_from_monday() as i64)
        % 7;
    let mut sched_date = local.date_naive() - Duration::days(days_since);
    let mut sched_dt = resolve_local_datetime(tz, sched_date, target_time)?;
    if sched_dt.with_timezone(&Utc) > now_utc {
        sched_date -= Duration::days(7);
        sched_dt = resolve_local_datetime(tz, sched_date, target_time)?;
    }

    let elapsed = now_utc.signed_duration_since(sched_dt.with_timezone(&Utc));
    if elapsed < Duration::zero() || elapsed > Duration::hours(48) {
        return None;
    }

    let iso = sched_date.iso_week();
    let iso_week = format!("{:04}-W{:02}", iso.year(), iso.week());
    if last_sent_iso_week == Some(iso_week.as_str()) {
        return None;
    }
    Some(iso_week)
}

/// Returns `true` when `now_utc` falls inside US Eastern Mon–Fri (used to skip
/// weekend polling for feeds that only publish on business days).
pub fn is_weekday_et(now_utc: DateTime<Utc>) -> bool {
    let et = now_utc.with_timezone(&chrono_tz::America::New_York);
    !matches!(et.weekday(), Weekday::Sat | Weekday::Sun)
}

/// Returns `true` during SEC EDGAR's filing acceptance window (Mon–Fri, 06:00–22:00 US Eastern).
pub fn is_sec_filing_window(now_utc: DateTime<Utc>) -> bool {
    let et = now_utc.with_timezone(&chrono_tz::America::New_York);
    if matches!(et.weekday(), Weekday::Sat | Weekday::Sun) {
        return false;
    }
    let hour = et.time().hour();
    (6..22).contains(&hour)
}

/// Returns the most recently ended calendar quarter-end strictly before `today`
/// (e.g. `2026-05-10` -> `2026-03-31`, `2026-01-15` -> `2025-12-31`).
pub fn most_recently_ended_quarter(today: NaiveDate) -> NaiveDate {
    let year = today.year();
    let candidates = [
        NaiveDate::from_ymd_opt(year, 12, 31).unwrap(),
        NaiveDate::from_ymd_opt(year, 9, 30).unwrap(),
        NaiveDate::from_ymd_opt(year, 6, 30).unwrap(),
        NaiveDate::from_ymd_opt(year, 3, 31).unwrap(),
        NaiveDate::from_ymd_opt(year - 1, 12, 31).unwrap(),
    ];
    candidates
        .into_iter()
        .find(|&q| q < today)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(year - 1, 12, 31).unwrap())
}

/// Decides whether an asset with a known `sec_cik` should be checked for new SEC
/// submissions now (only during US EDGAR filing hours, only when at least one SEC
/// or runway alert policy is enabled for `scope`, and only once the configured
/// per-scope interval has elapsed).
pub fn should_poll_asset_sec(
    scope: AlertScope,
    last_synced_at: Option<DateTime<Utc>>,
    held_interval_hours: u64,
    watch_interval_hours: u64,
    now_utc: DateTime<Utc>,
    policies: &HashMap<AlertKind, AlertPolicy>,
) -> bool {
    if !is_sec_filing_window(now_utc) {
        return false;
    }
    let sec_kinds = [
        AlertKind::SecMaterial8K,
        AlertKind::SecDilution,
        AlertKind::SecFinancial,
        AlertKind::SecOwnership,
        AlertKind::LowRunway,
    ];
    let any_active = sec_kinds
        .iter()
        .any(|&kind| resolve_delivery_mode(policies, kind, scope) != AlertDeliveryMode::Off);
    if !any_active {
        return false;
    }
    let interval_hours = match scope {
        AlertScope::Held => held_interval_hours,
        AlertScope::Watchlist => watch_interval_hours,
        AlertScope::Fund => return false,
    };
    match last_synced_at {
        None => true,
        Some(prev) => now_utc.signed_duration_since(prev) >= Duration::hours(interval_hours as i64),
    }
}

/// Quarter-aware 13F polling gate: checks at most once per 24h *only* while a tracked fund
/// is still missing a 13F-HR filing for the most recently ended calendar quarter. Once that
/// quarter is synced, returns `false` until the next quarter ends.
pub fn should_poll_fund_13f(
    latest_synced_period: Option<NaiveDate>,
    last_checked_at: Option<DateTime<Utc>>,
    now_utc: DateTime<Utc>,
) -> bool {
    let et_today = now_utc
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    let target_quarter = most_recently_ended_quarter(et_today);
    if latest_synced_period.is_some_and(|p| p >= target_quarter) {
        return false;
    }
    match last_checked_at {
        None => true,
        Some(prev) => now_utc.signed_duration_since(prev) >= Duration::hours(24),
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::domain::asset::{AssetType, Currency, Ticker};
    use crate::domain::research::{CatalystType, RunwayTier};
    use crate::ids::CatalystId;

    fn sample_asset(sym: &str) -> Asset {
        Asset::new(
            Ticker::new(sym),
            format!("{sym} Therapeutics"),
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        )
    }

    #[test]
    fn catalyst_1d_held_promotes_weekly_digest_to_instant_push() {
        let asset = sample_asset("VKTX");
        let now = Utc.with_ymd_and_hms(2026, 8, 13, 12, 0, 0).unwrap();
        let cat = Catalyst {
            id: CatalystId::new(),
            asset_id: asset.id(),
            program_id: None,
            trial_id: None,
            title: "Phase 3 topline".into(),
            catalyst_type: CatalystType::Phase3Readout,
            date_precision: DatePrecision::Exact,
            target_date: NaiveDate::from_ymd_opt(2026, 8, 14).unwrap(),
            date_label: "2026-08-14".into(),
            impact: CatalystImpact::Binary,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        let policies = policy_map(&default_alert_policies());
        let cfg = AlertEvalConfig::default();

        let held_alerts = evaluate_catalyst_alerts(
            &asset,
            AlertScope::Held,
            std::slice::from_ref(&cat),
            &policies,
            &cfg,
            now,
        );
        assert_eq!(held_alerts.len(), 1);
        assert_eq!(held_alerts[0].delivery_mode, AlertDeliveryMode::InstantPush);
        assert_eq!(held_alerts[0].severity, AlertSeverity::Critical);
        assert!(
            held_alerts[0]
                .dedupe_key
                .contains(":2026-08-14:1d:held:instant_push")
        );

        // Watchlist stays WeeklyDigest even at 1d, with a distinct dedupe key so
        // buying the stock later the same day still triggers the promoted Held push.
        let watch_alerts = evaluate_catalyst_alerts(
            &asset,
            AlertScope::Watchlist,
            std::slice::from_ref(&cat),
            &policies,
            &cfg,
            now,
        );
        assert_eq!(watch_alerts.len(), 1);
        assert_eq!(
            watch_alerts[0].delivery_mode,
            AlertDeliveryMode::WeeklyDigest
        );
        assert_ne!(held_alerts[0].dedupe_key, watch_alerts[0].dedupe_key);

        // Rescheduling the catalyst changes target_date -> new dedupe key.
        let mut rescheduled = cat.clone();
        rescheduled.target_date = NaiveDate::from_ymd_opt(2026, 8, 20).unwrap();
        let resched_now = Utc.with_ymd_and_hms(2026, 8, 19, 12, 0, 0).unwrap();
        let resched_alerts = evaluate_catalyst_alerts(
            &asset,
            AlertScope::Held,
            &[rescheduled],
            &policies,
            &cfg,
            resched_now,
        );
        assert_eq!(resched_alerts.len(), 1);
        assert_ne!(resched_alerts[0].dedupe_key, held_alerts[0].dedupe_key);

        // Fuzzy-date catalysts must NOT fire exact 1d Critical InstantPush alerts.
        let mut fuzzy = cat;
        fuzzy.date_precision = DatePrecision::Quarter;
        fuzzy.date_label = "Q3 2026".into();
        let fuzzy_alerts =
            evaluate_catalyst_alerts(&asset, AlertScope::Held, &[fuzzy], &policies, &cfg, now);
        assert!(fuzzy_alerts.is_empty());
    }

    #[test]
    fn price_spike_respects_scope_policy_and_threshold() {
        let asset = sample_asset("VKTX");
        let now = Utc.with_ymd_and_hms(2026, 12, 4, 15, 0, 0).unwrap();
        let policies = policy_map(&default_alert_policies());
        let cfg = AlertEvalConfig::default();

        // Held default threshold is 10%, InstantPush
        assert!(
            evaluate_price_spike_alert(
                &asset,
                AlertScope::Held,
                dec!(50),
                dec!(9.5),
                now,
                &policies,
                &cfg,
                now
            )
            .is_none()
        );
        let spike = evaluate_price_spike_alert(
            &asset,
            AlertScope::Held,
            dec!(55),
            dec!(-12.4),
            now,
            &policies,
            &cfg,
            now,
        )
        .expect("spike emitted");
        assert_eq!(spike.delivery_mode, AlertDeliveryMode::InstantPush);
        assert!(spike.dedupe_key.ends_with(":2026-12-04:down"));

        // Stale quote (>24h old, e.g. Sunday reading Friday's close) is skipped
        let stale_as_of = now - Duration::hours(30);
        assert!(
            evaluate_price_spike_alert(
                &asset,
                AlertScope::Held,
                dec!(55),
                dec!(-15.0),
                stale_as_of,
                &policies,
                &cfg,
                now
            )
            .is_none()
        );

        // Watchlist default for PriceSpike is Off
        assert!(
            evaluate_price_spike_alert(
                &asset,
                AlertScope::Watchlist,
                dec!(55),
                dec!(25),
                now,
                &policies,
                &cfg,
                now
            )
            .is_none()
        );
    }

    #[test]
    fn press_release_skips_stale_and_non_material_items() {
        let asset = sample_asset("VKTX");
        let now = Utc.with_ymd_and_hms(2026, 12, 4, 15, 0, 0).unwrap();
        let policies = policy_map(&default_alert_policies());
        let cfg = AlertEvalConfig::default();

        let prs = vec![
            PressRelease {
                asset_id: asset.id(),
                guid: "fresh-mat".into(),
                source: "GlobeNewswire".into(),
                title: "FDA Grants Fast Track".into(),
                url: Some("https://example.com/1".into()),
                published_at: now - Duration::hours(2),
                is_material_pr: true,
                fetched_at: now,
            },
            PressRelease {
                asset_id: asset.id(),
                guid: "fresh-nonmat".into(),
                source: "GlobeNewswire".into(),
                title: "Appoints VP".into(),
                url: None,
                published_at: now - Duration::hours(1),
                is_material_pr: false,
                fetched_at: now,
            },
            PressRelease {
                asset_id: asset.id(),
                guid: "stale-mat".into(),
                source: "GlobeNewswire".into(),
                title: "Old FDA News".into(),
                url: None,
                published_at: now - Duration::hours(72),
                is_material_pr: true,
                fetched_at: now,
            },
        ];

        let alerts =
            evaluate_press_release_alerts(&asset, AlertScope::Held, &prs, &policies, &cfg, now);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].dedupe_key, format!("pr:{}:fresh-mat", asset.id()));
    }

    #[test]
    fn weekly_digest_prioritizes_held_before_watchlist_and_detects_fuzzy_windows() {
        let held_asset = sample_asset("VKTX");
        let watch_asset = sample_asset("CRNX");
        let now = Utc.with_ymd_and_hms(2026, 6, 29, 8, 0, 0).unwrap(); // 2 days before Q3 starts

        let q3_cat = Catalyst {
            id: CatalystId::new(),
            asset_id: held_asset.id(),
            program_id: None,
            trial_id: None,
            title: "Phase 2 data".into(),
            catalyst_type: CatalystType::Phase2Readout,
            date_precision: DatePrecision::Quarter,
            target_date: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
            date_label: "Q3 2026".into(),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };
        let low_runway = RunwaySummary {
            reporting_currency: "USD".into(),
            total_cash: Some(dec!(50_000_000)),
            cash_is_override: false,
            total_debt: None,
            debt_is_override: false,
            net_cash: Some(dec!(50_000_000)),
            effective_quarterly_burn: Some(dec!(18_000_000)),
            burn_is_override: false,
            monthly_burn: Some(dec!(6_000_000)),
            runway_months: Some(dec!(8.3)),
            reported_runway_months: Some(dec!(8.3)),
            anchor_date: None,
            elapsed_months: None,
            cash_out_date: NaiveDate::from_ymd_opt(2027, 3, 1),
            status: RunwayStatus::Burning,
            tier: RunwayTier::Critical,
            dilution_1y_pct: None,
            dilution_3y_pct: None,
            rd_expense_ttm: None,
            shares_outstanding: None,
            period_end_date: None,
        };

        let held_cats = [q3_cat];
        let inputs = vec![
            DigestAssetInput {
                asset: &held_asset,
                scope: AlertScope::Held,
                catalysts: &held_cats,
                runway: Some(&low_runway),
            },
            DigestAssetInput {
                asset: &watch_asset,
                scope: AlertScope::Watchlist,
                catalysts: &[],
                runway: Some(&low_runway),
            },
        ];

        let policies = policy_map(&default_alert_policies());
        let pending_cat_alert = ResearchAlert {
            id: crate::ids::ResearchAlertId::new(),
            asset_id: Some(held_asset.id()),
            fund_id: None,
            scope: AlertScope::Held,
            dedupe_key: "catalyst:dup".into(),
            kind: AlertKind::CatalystUpcoming,
            delivery_mode: AlertDeliveryMode::WeeklyDigest,
            severity: AlertSeverity::Info,
            title: "Duplicate catalyst alert".into(),
            body: "Already in live section".into(),
            link_target: None,
            triggered_at: now,
            read_at: None,
            notified_at: None,
        };
        let digest = build_weekly_digest(
            &inputs,
            std::slice::from_ref(&pending_cat_alert),
            &HashMap::new(),
            &policies,
            dec!(12),
            7,
            now,
        );
        assert_eq!(digest.held.catalysts.len(), 1);
        assert_eq!(digest.held.low_runway.len(), 1);
        assert_eq!(digest.watchlist.low_runway.len(), 1);
        // Pending CatalystUpcoming is deduplicated from `held.alerts` yet still tracked for notification.
        assert!(digest.held.alerts.is_empty());
        assert_eq!(digest.included_alert_ids(), vec![pending_cat_alert.id]);

        // Turning LowRunway Off for Watchlist hides it from the digest.
        let mut custom_policies = policies.clone();
        custom_policies
            .get_mut(&AlertKind::LowRunway)
            .unwrap()
            .watchlist_mode = AlertDeliveryMode::Off;
        let filtered = build_weekly_digest(
            &inputs,
            &[],
            &HashMap::new(),
            &custom_policies,
            dec!(12),
            7,
            now,
        );
        assert!(filtered.watchlist.low_runway.is_empty());

        let md = render_digest_markdown(&digest);
        let held_pos = md.find("Portfolio Holdings").unwrap();
        let watch_pos = md.find("Watchlist").unwrap();
        assert!(held_pos < watch_pos);
        assert!(md.contains("Q3 2026"));
    }

    #[test]
    fn should_send_weekly_digest_respects_iana_dst_and_iso_week_dedupe() {
        // 2026-07-06 is a Monday in summer (America/New_York is UTC-4 during EDT).
        // 11:30 UTC = 07:30 EDT (before 08:00), 12:05 UTC = 08:05 EDT (due!).
        let before = Utc.with_ymd_and_hms(2026, 7, 6, 11, 30, 0).unwrap();
        let after = Utc.with_ymd_and_hms(2026, 7, 6, 12, 5, 0).unwrap();

        assert_eq!(
            should_send_weekly_digest(before, "monday", "08:00", "America/New_York", None),
            None
        );
        let due = should_send_weekly_digest(after, "monday", "08:00", "America/New_York", None)
            .expect("should fire at 08:05 EDT");
        assert_eq!(due, "2026-W28");

        // Restart-safe dedupe prevents sending twice in the same ISO week
        assert_eq!(
            should_send_weekly_digest(after, "monday", "08:00", "America/New_York", Some(&due)),
            None
        );

        // Catch-up window: if host was off on Monday, Tuesday morning still sends W28
        let tuesday = Utc.with_ymd_and_hms(2026, 7, 7, 14, 0, 0).unwrap();
        assert_eq!(
            should_send_weekly_digest(tuesday, "monday", "08:00", "America/New_York", None),
            Some("2026-W28".to_string())
        );

        // Past 48h catch-up window does not fire mid-week
        let thursday = Utc.with_ymd_and_hms(2026, 7, 9, 14, 0, 0).unwrap();
        assert_eq!(
            should_send_weekly_digest(thursday, "monday", "08:00", "America/New_York", None),
            None
        );

        // Invalid timezone returns None rather than silently using UTC
        assert_eq!(
            should_send_weekly_digest(after, "monday", "08:00", "Not/A_Zone", None),
            None
        );
    }

    #[test]
    fn sec_filing_window_respects_eastern_business_hours_and_weekends() {
        // Monday 2026-05-11 10:00 EDT (14:00 UTC) -> open
        let mon_open = Utc.with_ymd_and_hms(2026, 5, 11, 14, 0, 0).unwrap();
        assert!(is_sec_filing_window(mon_open));
        assert!(is_weekday_et(mon_open));

        // Monday 2026-05-11 04:30 EDT (08:30 UTC) -> before 06:00 ET
        let mon_early = Utc.with_ymd_and_hms(2026, 5, 11, 8, 30, 0).unwrap();
        assert!(!is_sec_filing_window(mon_early));

        // Monday 2026-05-11 22:30 EDT (Tuesday 02:30 UTC) -> after 22:00 ET
        let mon_late = Utc.with_ymd_and_hms(2026, 5, 12, 2, 30, 0).unwrap();
        assert!(!is_sec_filing_window(mon_late));

        // Saturday 2026-05-16 14:00 UTC -> weekend closed
        let sat = Utc.with_ymd_and_hms(2026, 5, 16, 14, 0, 0).unwrap();
        assert!(!is_sec_filing_window(sat));
        assert!(!is_weekday_et(sat));
    }

    #[test]
    fn fund_13f_polling_goes_quiet_once_latest_quarter_is_synced() {
        // On 2026-05-10, most recently ended quarter is 2026-03-31
        let now = Utc.with_ymd_and_hms(2026, 5, 10, 15, 0, 0).unwrap();
        assert_eq!(
            most_recently_ended_quarter(NaiveDate::from_ymd_opt(2026, 5, 10).unwrap()),
            NaiveDate::from_ymd_opt(2026, 3, 31).unwrap()
        );
        assert_eq!(
            most_recently_ended_quarter(NaiveDate::from_ymd_opt(2026, 1, 5).unwrap()),
            NaiveDate::from_ymd_opt(2025, 12, 31).unwrap()
        );

        // Missing Q1 2026 (only has Q4 2025) -> polls once per 24h
        let q4_2025 = NaiveDate::from_ymd_opt(2025, 12, 31);
        assert!(should_poll_fund_13f(q4_2025, None, now));
        assert!(!should_poll_fund_13f(
            q4_2025,
            Some(now - Duration::hours(6)),
            now
        ));
        assert!(should_poll_fund_13f(
            q4_2025,
            Some(now - Duration::hours(25)),
            now
        ));

        // Already synced Q1 2026 -> completely quiet until Q2 ends
        let q1_2026 = NaiveDate::from_ymd_opt(2026, 3, 31);
        assert!(!should_poll_fund_13f(q1_2026, None, now));
    }

    #[test]
    fn asset_sec_polling_respects_policy_scope_and_interval() {
        let now = Utc.with_ymd_and_hms(2026, 5, 11, 15, 0, 0).unwrap(); // Mon 11:00 EDT
        let policies = policy_map(&default_alert_policies());

        // Held: 3h interval
        assert!(should_poll_asset_sec(
            AlertScope::Held,
            Some(now - Duration::hours(4)),
            3,
            24,
            now,
            &policies
        ));
        assert!(!should_poll_asset_sec(
            AlertScope::Held,
            Some(now - Duration::hours(2)),
            3,
            24,
            now,
            &policies
        ));

        // Watchlist: 24h interval
        assert!(!should_poll_asset_sec(
            AlertScope::Watchlist,
            Some(now - Duration::hours(12)),
            3,
            24,
            now,
            &policies
        ));
        assert!(should_poll_asset_sec(
            AlertScope::Watchlist,
            Some(now - Duration::hours(25)),
            3,
            24,
            now,
            &policies
        ));

        // All SEC policies Off -> skips completely
        let mut all_off = policies.clone();
        for kind in [
            AlertKind::SecMaterial8K,
            AlertKind::SecDilution,
            AlertKind::SecFinancial,
            AlertKind::SecOwnership,
            AlertKind::LowRunway,
        ] {
            if let Some(p) = all_off.get_mut(&kind) {
                p.held_mode = AlertDeliveryMode::Off;
            }
        }
        assert!(!should_poll_asset_sec(
            AlertScope::Held,
            None,
            3,
            24,
            now,
            &all_off
        ));
    }

    #[test]
    fn trial_shift_amendment_dedupe_key_is_bounded_and_distinct() {
        use crate::domain::research::{TrialAmendment, TrialAmendmentKind};
        use crate::ids::ClinicalTrialId;

        let now = Utc::now();
        let asset = sample_asset("VKTX");
        let policies = policy_map(&default_alert_policies());
        let trial_id = ClinicalTrialId::new();
        let trial = ClinicalTrial {
            id: trial_id,
            asset_id: asset.id(),
            program_id: None,
            nct_id: "NCT05551234".into(),
            brief_title: "Pivotal Phase 3".into(),
            phase: "Phase 3".into(),
            overall_status: "RECRUITING".into(),
            conditions: vec![],
            interventions: vec![],
            enrollment: Some(300),
            primary_completion_date: None,
            primary_completion_precision: None,
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            protocol: None,
            endpoint_hardness_override: None,
            source: "clinicaltrials_gov".into(),
            external_id: None,
            last_synced_at: Some(now),
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        let long_ep_a = "A".repeat(600);
        let long_ep_b = "B".repeat(600);
        let diff_a = TrialDiff {
            trial_id,
            nct_id: trial.nct_id.clone(),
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
                new_value: Some(long_ep_a),
                severity: TrialAmendmentSeverity::Critical,
                summary: "Primary endpoint(s) amended (1 -> 1 measures)".into(),
            }],
        };
        let diff_b = TrialDiff {
            amendments: vec![TrialAmendment {
                kind: TrialAmendmentKind::PrimaryEndpointChanged,
                field: "primary_outcomes".into(),
                old_value: Some("Overall Survival".into()),
                new_value: Some(long_ep_b),
                severity: TrialAmendmentSeverity::Critical,
                summary: "Primary endpoint(s) amended (1 -> 1 measures)".into(),
            }],
            ..diff_a.clone()
        };

        let alert_a1 =
            evaluate_trial_shift_alert(&asset, AlertScope::Held, &trial, &diff_a, &policies, now)
                .expect("alert a1");
        let alert_a2 =
            evaluate_trial_shift_alert(&asset, AlertScope::Held, &trial, &diff_a, &policies, now)
                .expect("alert a2");
        let alert_b =
            evaluate_trial_shift_alert(&asset, AlertScope::Held, &trial, &diff_b, &policies, now)
                .expect("alert b");

        assert!(alert_a1.dedupe_key.len() < 128);
        assert_eq!(alert_a1.dedupe_key, alert_a2.dedupe_key);
        assert_ne!(alert_a1.dedupe_key, alert_b.dedupe_key);
        assert_eq!(alert_a1.severity, AlertSeverity::Critical);
    }

    #[test]
    fn class_read_through_alerts_fire_for_trial_halt_and_catalyst_miss() {
        use crate::domain::asset::{AssetType, Currency, Ticker};
        use crate::domain::research::{
            CatalystImpact, CatalystType, ClinicalTrial, TrialProtocolDetails,
        };
        use crate::ids::{CatalystId, ClinicalTrialId};

        let now = Utc::now();
        let policies: HashMap<AlertKind, AlertPolicy> = default_alert_policies()
            .into_iter()
            .map(|p| (p.alert_kind, p))
            .collect();

        let rival = Asset::new(
            Ticker::new("RIVL"),
            "Rival Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let held = Asset::new(
            Ticker::new("MINE"),
            "My Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );

        let peers = vec![ClassReadThroughPeer {
            asset: held.clone(),
            scope: AlertScope::Held,
            shared_targets: vec!["KRAS".into()],
            affected_programs: vec!["MINE-101".into()],
            signed_outcome: None,
            attribution_summary: None,
        }];

        let trial = ClinicalTrial {
            id: ClinicalTrialId::new(),
            asset_id: rival.id(),
            program_id: None,
            nct_id: "NCT05550001".into(),
            brief_title: "Phase 2 KRAS study".into(),
            phase: "PHASE2".into(),
            overall_status: "TERMINATED".into(),
            enrollment: Some(120),
            conditions: vec!["NSCLC".into()],
            interventions: vec!["RIVL-1".into()],
            primary_completion_date: None,
            primary_completion_precision: Some(DatePrecision::Exact),
            completion_date: None,
            prev_status: None,
            prev_primary_completion_date: None,
            last_synced_at: Some(now),
            source: "clinicaltrials_gov".into(),
            external_id: Some("NCT05550001".into()),
            protocol: Some(TrialProtocolDetails {
                why_stopped: Some("Lack of efficacy at interim".into()),
                ..Default::default()
            }),
            endpoint_hardness_override: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        let trial_alerts = evaluate_class_read_through_trial_alerts(
            &rival,
            Some("RIVL-1"),
            &trial,
            Some("RECRUITING"),
            &peers,
            &policies,
            now,
        );
        assert_eq!(trial_alerts.len(), 1);
        assert_eq!(trial_alerts[0].kind, AlertKind::ClassReadThrough);
        assert_eq!(trial_alerts[0].severity, AlertSeverity::Critical);
        assert_eq!(trial_alerts[0].asset_id, Some(held.id()));
        assert!(trial_alerts[0].title.contains("KRAS"));
        assert!(trial_alerts[0].body.contains("Lack of efficacy"));

        // Unchanged status should NOT re-fire
        let duplicate = evaluate_class_read_through_trial_alerts(
            &rival,
            Some("RIVL-1"),
            &trial,
            Some("TERMINATED"),
            &peers,
            &policies,
            now,
        );
        assert!(duplicate.is_empty());

        // Missing/blank old_status should NOT fire (no observed transition)
        assert!(
            evaluate_class_read_through_trial_alerts(
                &rival,
                Some("RIVL-1"),
                &trial,
                None,
                &peers,
                &policies,
                now,
            )
            .is_empty()
        );

        // Missed catalyst should fire ClassReadThrough on transition
        let catalyst = Catalyst {
            id: CatalystId::new(),
            asset_id: rival.id(),
            program_id: None,
            trial_id: None,
            title: "Phase 2 Topline".into(),
            catalyst_type: CatalystType::default(),
            date_precision: DatePrecision::Exact,
            target_date: now.date_naive(),
            date_label: now.date_naive().to_string(),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Miss,
            outcome_notes: "Missed PFS primary endpoint".into(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        };

        let cat_alerts = evaluate_class_read_through_catalyst_alerts(
            &rival,
            Some("RIVL-1"),
            &catalyst,
            Some(CatalystOutcome::Upcoming),
            &peers,
            &policies,
            now,
        );
        assert_eq!(cat_alerts.len(), 1);
        assert_eq!(cat_alerts[0].kind, AlertKind::ClassReadThrough);
        assert!(cat_alerts[0].body.contains("Missed PFS primary endpoint"));

        // Editing an already-missed catalyst should NOT re-fire
        assert!(
            evaluate_class_read_through_catalyst_alerts(
                &rival,
                Some("RIVL-1"),
                &catalyst,
                Some(CatalystOutcome::Miss),
                &peers,
                &policies,
                now,
            )
            .is_empty()
        );

        // Duplicate peer entries merge targets/programs into one alert
        let dup_peers = vec![
            ClassReadThroughPeer {
                asset: held.clone(),
                scope: AlertScope::Watchlist,
                shared_targets: vec!["KRAS".into(), " ".into()],
                affected_programs: vec!["MINE-101".into()],
                signed_outcome: None,
                attribution_summary: None,
            },
            ClassReadThroughPeer {
                asset: held.clone(),
                scope: AlertScope::Held,
                shared_targets: vec!["EGFR".into(), "KRAS".into()],
                affected_programs: vec!["MINE-202".into()],
                signed_outcome: None,
                attribution_summary: None,
            },
            ClassReadThroughPeer {
                asset: held.clone(),
                scope: AlertScope::Fund,
                shared_targets: vec!["BRAF".into()],
                affected_programs: vec![],
                signed_outcome: None,
                attribution_summary: None,
            },
        ];
        let merged_alerts = evaluate_class_read_through_catalyst_alerts(
            &rival,
            Some(" "),
            &catalyst,
            Some(CatalystOutcome::Upcoming),
            &dup_peers,
            &policies,
            now,
        );
        assert_eq!(merged_alerts.len(), 1);
        assert_eq!(merged_alerts[0].scope, AlertScope::Held);
        assert!(merged_alerts[0].title.contains("EGFR, KRAS"));
        assert!(!merged_alerts[0].title.contains("BRAF"));
        assert!(merged_alerts[0].body.contains("MINE-101, MINE-202"));
        assert!(!merged_alerts[0].body.contains("()"));
    }
}
