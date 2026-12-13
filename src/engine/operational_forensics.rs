//! Phase 8A pure engine: Zero-Cost Operational Distress Convergence (Feature #7a).
//!
//! Strictly requires multi-source convergence clusters (never fires on isolated
//! single-source noise). Zero I/O; exact `Decimal` math.

use chrono::NaiveDate;
use rust_decimal::dec;

use crate::domain::funds::{FundPositionAction, TickerFundOwnershipSummary};
use crate::domain::operational_forensics::{
    DistressLevel, Material8kItem, OperationalClusterKind, OperationalConvergenceCluster,
    OperationalForensicsReport, OperationalSignalEvidence,
};
use crate::domain::research::{
    Catalyst, CatalystImpact, CatalystOutcome, ClinicalTrial, FilingCategory, SecFiling,
    TrialAmendmentKind, TrialRevision,
};
use crate::engine::trial_analysis::compute_lead_trial_rigor;
use crate::ids::AssetId;

/// Human-readable label for high-signal SEC Form 8-K item codes.
pub fn material_8k_item_label(code: &str) -> Option<&'static str> {
    match code.trim() {
        "1.02" => Some("Termination of a Material Definitive Agreement"),
        "2.05" => Some("Costs Associated with Exit or Disposal / Restructuring"),
        "3.01" => Some("Notice of Delisting or Failure to Satisfy Listing Rule"),
        "5.02" => Some("Departure of Directors or Certain Officers"),
        "8.01" => Some("Other Material Events"),
        _ => None,
    }
}

fn is_governance_distress_8k_item(code: &str) -> bool {
    matches!(code.trim(), "1.02" | "2.05" | "3.01" | "5.02")
}

fn fnv1a64_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn revision_has_material_drift(rev: &TrialRevision) -> bool {
    rev.amendments.iter().any(|a| match a.kind {
        TrialAmendmentKind::PrimaryEndpointChanged
        | TrialAmendmentKind::WhyStoppedAdded
        | TrialAmendmentKind::OutcomeTimeframeChanged
        | TrialAmendmentKind::SiteFootprintShrunk => true,
        TrialAmendmentKind::StatusChanged => a.new_value.as_deref().is_some_and(|s| {
            matches!(
                s.trim().to_ascii_uppercase().as_str(),
                "TERMINATED" | "SUSPENDED" | "WITHDRAWN"
            )
        }),
        TrialAmendmentKind::EnrollmentChanged => {
            let old_n = a.old_value.as_deref().and_then(|s| s.parse::<i64>().ok());
            let new_n = a.new_value.as_deref().and_then(|s| s.parse::<i64>().ok());
            matches!((old_n, new_n), (Some(o), Some(n)) if n < o)
        }
        TrialAmendmentKind::PrimaryCompletionChanged => {
            let old_d = a
                .old_value
                .as_deref()
                .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
            let new_d = a
                .new_value
                .as_deref()
                .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
            matches!((old_d, new_d), (Some(o), Some(n)) if n > o)
        }
        _ => false,
    })
}

/// Detect 120-day multi-source operational distress clusters across SEC filings,
/// ClinicalTrials.gov revisions, upcoming catalysts, and 13F specialist ownership.
pub fn detect_operational_convergence(
    asset_id: AssetId,
    filings: &[SecFiling],
    trials: &[ClinicalTrial],
    revisions: &[TrialRevision],
    catalysts: &[Catalyst],
    fund_ownership: Option<&TickerFundOwnershipSummary>,
    as_of: NaiveDate,
) -> OperationalForensicsReport {
    let mut recent_material_8k_items: Vec<Material8kItem> = Vec::new();
    for f in filings {
        if (as_of - f.filing_date).num_days() > 365 {
            continue;
        }
        for code in &f.items {
            if let Some(label) = material_8k_item_label(code) {
                recent_material_8k_items.push(Material8kItem {
                    accession_number: f.accession_number.clone(),
                    filing_date: f.filing_date,
                    item_code: code.trim().to_string(),
                    item_label: label.to_string(),
                    sec_url: f.sec_url.clone(),
                });
            }
        }
    }
    recent_material_8k_items.sort_by(|a, b| {
        b.filing_date
            .cmp(&a.filing_date)
            .then_with(|| a.item_code.cmp(&b.item_code))
    });

    let mut clusters: Vec<OperationalConvergenceCluster> = Vec::new();

    // Cluster 1: Governance / Partner Termination + Trial Drift (within ±90d, inside 120d span)
    let gov_filings: Vec<(&SecFiling, &str)> = filings
        .iter()
        .filter(|f| (as_of - f.filing_date).num_days() <= 240)
        .flat_map(|f| {
            f.items
                .iter()
                .filter(|c| is_governance_distress_8k_item(c))
                .map(move |c| (f, c.as_str()))
        })
        .collect();

    let drift_revs: Vec<&TrialRevision> = revisions
        .iter()
        .filter(|r| (as_of - r.detected_at.date_naive()).num_days() <= 240)
        .filter(|r| revision_has_material_drift(r))
        .collect();

    if !gov_filings.is_empty() && !drift_revs.is_empty() {
        let mut matched_signals = Vec::new();
        let mut min_date: Option<NaiveDate> = None;
        let mut max_date: Option<NaiveDate> = None;
        let mut fp_parts = Vec::new();

        for (filing, code) in &gov_filings {
            for rev in &drift_revs {
                let rev_date = rev.detected_at.date_naive();
                if (filing.filing_date - rev_date).num_days().abs() <= 90 {
                    let label = material_8k_item_label(code).unwrap_or("Material 8-K");
                    matched_signals.push(OperationalSignalEvidence {
                        source: format!("SEC 8-K Item {code}"),
                        date: filing.filing_date,
                        summary: format!("{label} ({})", filing.accession_number),
                    });
                    matched_signals.push(OperationalSignalEvidence {
                        source: format!("CT.gov {}", rev.nct_id),
                        date: rev_date,
                        summary: rev.summary.clone(),
                    });
                    min_date = Some(min_date.map_or(filing.filing_date.min(rev_date), |d| {
                        d.min(filing.filing_date).min(rev_date)
                    }));
                    max_date = Some(max_date.map_or(filing.filing_date.max(rev_date), |d| {
                        d.max(filing.filing_date).max(rev_date)
                    }));
                    fp_parts.push(format!("{}:{}:{}", filing.accession_number, code, rev.id));
                }
            }
        }

        if let (Some(ws), Some(we)) = (min_date, max_date)
            && (we - ws).num_days() <= 120
        {
            fp_parts.sort();
            fp_parts.dedup();
            // Deduplicate signal rows cleanly
            matched_signals
                .sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.source.cmp(&b.source)));
            matched_signals.dedup();
            let fp = fnv1a64_hex(&format!("gov_drift:{asset_id}:{}", fp_parts.join("|")));
            let evidence = matched_signals
                .iter()
                .map(|s| format!("{} ({}): {}", s.source, s.date, s.summary))
                .collect();
            clusters.push(OperationalConvergenceCluster {
                kind: OperationalClusterKind::GovernanceTrialDrift,
                severity: DistressLevel::High,
                title: "Governance / partner 8-K clustered with clinical trial drift".to_string(),
                summary: format!(
                    "Detected {} governance/material 8-K item(s) within 90 days of material CT.gov protocol/status drift ({ws} to {we}).",
                    gov_filings.len()
                ),
                window_start: ws,
                window_end: we,
                window_days: (we - ws).num_days(),
                fingerprint: fp,
                evidence,
                signals: matched_signals,
            });
        }
    }

    // Cluster 2: Serial Primary-Completion Slippage (>=2 pushes totaling >=120d) + Dilution Shelf (within 120d)
    let mut push_events: Vec<(NaiveDate, String, i64)> = Vec::new();
    for rev in revisions {
        for amend in &rev.amendments {
            if amend.kind != TrialAmendmentKind::PrimaryCompletionChanged {
                continue;
            }
            let (Some(old_raw), Some(new_raw)) =
                (amend.old_value.as_deref(), amend.new_value.as_deref())
            else {
                continue;
            };
            let (Ok(old_d), Ok(new_d)) = (
                NaiveDate::parse_from_str(old_raw.trim(), "%Y-%m-%d"),
                NaiveDate::parse_from_str(new_raw.trim(), "%Y-%m-%d"),
            ) else {
                continue;
            };
            let delta = (new_d - old_d).num_days();
            if delta > 0 {
                push_events.push((rev.detected_at.date_naive(), rev.nct_id.clone(), delta));
            }
        }
    }
    let total_push_days: i64 = push_events.iter().map(|(_, _, d)| *d).sum();
    if push_events.len() >= 2 && total_push_days >= 120 {
        let latest_push_date = push_events
            .iter()
            .map(|(d, _, _)| *d)
            .max()
            .unwrap_or(as_of);
        let nearby_shelf: Vec<&SecFiling> = filings
            .iter()
            .filter(|f| {
                f.category == FilingCategory::Dilution
                    && (f.filing_date - latest_push_date).num_days().abs() <= 120
            })
            .collect();
        if !nearby_shelf.is_empty() {
            let mut signals: Vec<OperationalSignalEvidence> = push_events
                .iter()
                .map(|(d, nct, delta)| OperationalSignalEvidence {
                    source: format!("CT.gov {nct}"),
                    date: *d,
                    summary: format!("Primary completion pushed +{delta}d"),
                })
                .collect();
            for sf in &nearby_shelf {
                signals.push(OperationalSignalEvidence {
                    source: format!("SEC {}", sf.form_type),
                    date: sf.filing_date,
                    summary: format!("Dilution / shelf filing ({})", sf.accession_number),
                });
            }
            let ws = signals.iter().map(|s| s.date).min().unwrap_or(as_of);
            let we = signals.iter().map(|s| s.date).max().unwrap_or(as_of);
            let severity = if total_push_days >= 180 {
                DistressLevel::High
            } else {
                DistressLevel::Medium
            };
            let fp = fnv1a64_hex(&format!(
                "slip_shelf:{asset_id}:{}:{}:{}",
                push_events.len(),
                total_push_days,
                nearby_shelf[0].accession_number
            ));
            let evidence = signals
                .iter()
                .map(|s| format!("{} ({}): {}", s.source, s.date, s.summary))
                .collect();
            clusters.push(OperationalConvergenceCluster {
                kind: OperationalClusterKind::SerialSlippageShelf,
                severity,
                title: format!(
                    "Serial trial slippage (+{total_push_days}d) paired with dilution shelf"
                ),
                summary: format!(
                    "{} primary completion pushes totaling +{total_push_days} days coincided with {} SEC dilution/shelf filing(s).",
                    push_events.len(),
                    nearby_shelf.len()
                ),
                window_start: ws,
                window_end: we,
                window_days: (we - ws).num_days(),
                fingerprint: fp,
                evidence,
                signals,
            });
        }
    }

    // Cluster 3: Smart-Money Flight (>=2 specialist funds EXITED or TRIMMED >25%)
    // within 180d of an upcoming Binary/High catalyst on a weak trial (rigor < 65).
    let imminent_cat = catalysts
        .iter()
        .filter(|c| {
            c.outcome == CatalystOutcome::Upcoming
                && matches!(c.impact, CatalystImpact::Binary | CatalystImpact::High)
                && c.target_date >= as_of
                && (c.target_date - as_of).num_days() <= 180
        })
        .min_by_key(|c| c.target_date);
    let lead_rigor = compute_lead_trial_rigor(trials);

    if let (Some(cat), Some(rigor), Some(ownership)) = (imminent_cat, lead_rigor, fund_ownership)
        && rigor.total < dec!(65)
    {
        let fleeing_funds: Vec<_> = ownership
            .rows
            .iter()
            .filter(|f| {
                matches!(f.action, FundPositionAction::Exited)
                    || (matches!(f.action, FundPositionAction::Trimmed)
                        && f.share_delta_pct.is_some_and(|pct| pct <= dec!(-25)))
            })
            .collect();

        if fleeing_funds.len() >= 2 {
            let mut signals: Vec<OperationalSignalEvidence> = fleeing_funds
                .iter()
                .map(|f| OperationalSignalEvidence {
                    source: format!("13F {}", f.fund_short_name),
                    date: f.period_of_report,
                    summary: format!(
                        "{:?} position{}",
                        f.action,
                        f.share_delta_pct
                            .map(|p| format!(" ({p}%)"))
                            .unwrap_or_default()
                    ),
                })
                .collect();
            signals.push(OperationalSignalEvidence {
                source: "Catalyst & Rigor".to_string(),
                date: cat.target_date,
                summary: format!(
                    "{} in {}d with lead trial rigor Grade {} ({}/100)",
                    cat.title,
                    (cat.target_date - as_of).num_days(),
                    rigor.grade,
                    rigor.total
                ),
            });
            let ws = signals.iter().map(|s| s.date).min().unwrap_or(as_of);
            let we = signals.iter().map(|s| s.date).max().unwrap_or(as_of);
            let severity = if fleeing_funds.len() >= 3 {
                DistressLevel::High
            } else {
                DistressLevel::Medium
            };
            let fp = fnv1a64_hex(&format!(
                "sm_flight:{asset_id}:{}:{}",
                cat.id,
                fleeing_funds.len()
            ));
            let evidence = signals
                .iter()
                .map(|s| format!("{} ({}): {}", s.source, s.date, s.summary))
                .collect();
            clusters.push(OperationalConvergenceCluster {
                kind: OperationalClusterKind::SmartMoneyFlightWeakTrial,
                severity,
                title: format!(
                    "{} specialist funds exiting/trimming into low-rigor readout",
                    fleeing_funds.len()
                ),
                summary: format!(
                    "{} tracked funds exited or trimmed ≥25% ahead of '{}' ({}) while lead trial rigor is Grade {} ({}/100).",
                    fleeing_funds.len(),
                    cat.title,
                    cat.date_label,
                    rigor.grade,
                    rigor.total
                ),
                window_start: ws,
                window_end: we,
                window_days: (we - ws).num_days(),
                fingerprint: fp,
                evidence,
                signals,
            });
        }
    }

    let distress_level = clusters.iter().map(|c| c.severity).max();

    OperationalForensicsReport {
        asset_id,
        distress_level,
        clusters,
        recent_material_8k_items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::{TrialAmendment, TrialAmendmentSeverity};
    use crate::ids::{ClinicalTrialId, TrialRevisionId};
    use chrono::Utc;

    fn sample_filing(
        asset_id: AssetId,
        form: &str,
        date: NaiveDate,
        items: Vec<&str>,
    ) -> SecFiling {
        SecFiling {
            asset_id,
            accession_number: format!("0001-{form}-{date}"),
            form_type: form.into(),
            category: FilingCategory::from_form_type(form),
            filing_date: date,
            report_date: None,
            primary_document: None,
            description: None,
            sec_url: "https://www.sec.gov/example".into(),
            source: "sec_edgar".into(),
            items: items.into_iter().map(String::from).collect(),
        }
    }

    #[test]
    fn isolated_8k_502_without_trial_drift_does_not_fire_cluster() {
        let asset_id = AssetId::new();
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let filing = sample_filing(
            asset_id,
            "8-K",
            NaiveDate::from_ymd_opt(2026, 5, 10).unwrap(),
            vec!["5.02"],
        );
        let report =
            detect_operational_convergence(asset_id, &[filing], &[], &[], &[], None, today);
        assert!(report.clusters.is_empty());
        assert_eq!(report.distress_level, None);
        assert_eq!(report.recent_material_8k_items.len(), 1);
    }

    #[test]
    fn governance_8k_plus_enrollment_cut_fires_high_cluster() {
        let asset_id = AssetId::new();
        let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let filing = sample_filing(
            asset_id,
            "8-K",
            NaiveDate::from_ymd_opt(2026, 5, 10).unwrap(),
            vec!["5.02"],
        );
        let rev = TrialRevision {
            id: TrialRevisionId::new(),
            trial_id: ClinicalTrialId::new(),
            nct_id: "NCT05555555".into(),
            detected_at: NaiveDate::from_ymd_opt(2026, 5, 25)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap()
                .and_utc(),
            summary: "Enrollment cut 300 -> 210".into(),
            amendments: vec![TrialAmendment {
                kind: TrialAmendmentKind::EnrollmentChanged,
                field: "enrollment".into(),
                old_value: Some("300".into()),
                new_value: Some("210".into()),
                severity: TrialAmendmentSeverity::Critical,
                summary: "Enrollment cut".into(),
            }],
        };

        let report =
            detect_operational_convergence(asset_id, &[filing], &[], &[rev], &[], None, today);
        assert_eq!(report.clusters.len(), 1);
        assert_eq!(
            report.clusters[0].kind,
            OperationalClusterKind::GovernanceTrialDrift
        );
        assert_eq!(report.distress_level, Some(DistressLevel::High));
        let _ = Utc::now();
    }
}
