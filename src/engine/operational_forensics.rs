use chrono::NaiveDate;
use rust_decimal::dec;

use crate::domain::funds::{FundPositionAction::*, TickerFundOwnershipSummary};
use crate::domain::operational_forensics::{
    DistressLevel::{self, *},
    Material8kItem,
    OperationalClusterKind::*,
    OperationalConvergenceCluster, OperationalForensicsReport, OperationalSignalEvidence,
};
use crate::domain::research::{
    Catalyst, CatalystImpact as CI, CatalystOutcome::Upcoming, ClinicalTrial,
    FilingCategory::Dilution, SecFiling, TrialAmendmentKind::*, TrialRevision,
};
use crate::engine::math::{fnv1a64_hex, pick};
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

fn rev_drift(rev: &TrialRevision) -> bool {
    let pd = |o: Option<&str>| o.and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
    rev.amendments.iter().any(|a| match a.kind {
        PrimaryEndpointChanged | WhyStoppedAdded | OutcomeTimeframeChanged | SiteFootprintShrunk => true,
        StatusChanged => a.new_value.as_deref().is_some_and(|s| matches!(s.trim().to_ascii_uppercase().as_str(), "TERMINATED" | "SUSPENDED" | "WITHDRAWN")),
        EnrollmentChanged => matches!((a.old_value.as_deref().and_then(|s| s.parse::<i64>().ok()), a.new_value.as_deref().and_then(|s| s.parse::<i64>().ok())), (Some(o), Some(n)) if n < o),
        PrimaryCompletionChanged => matches!((pd(a.old_value.as_deref()), pd(a.new_value.as_deref())), (Some(o), Some(n)) if n > o),
        _ => false,
    })
}

fn mk_cl(
    kind: crate::domain::operational_forensics::OperationalClusterKind,
    severity: DistressLevel,
    title: String,
    summary: String,
    fp: String,
    signals: Vec<OperationalSignalEvidence>,
    as_of: NaiveDate,
) -> OperationalConvergenceCluster {
    let (ws, we) = (
        signals.iter().map(|s| s.date).min().unwrap_or(as_of),
        signals.iter().map(|s| s.date).max().unwrap_or(as_of),
    );
    OperationalConvergenceCluster {
        kind,
        severity,
        title,
        summary,
        window_start: ws,
        window_end: we,
        window_days: (we - ws).num_days(),
        fingerprint: fp,
        evidence: signals
            .iter()
            .map(|s| format!("{} ({}): {}", s.source, s.date, s.summary))
            .collect(),
        signals,
    }
}

/// Detect 120-day multi-source operational distress clusters.
pub fn detect_operational_convergence(
    asset_id: AssetId,
    filings: &[SecFiling],
    trials: &[ClinicalTrial],
    revisions: &[TrialRevision],
    catalysts: &[Catalyst],
    fund_ownership: Option<&TickerFundOwnershipSummary>,
    as_of: NaiveDate,
) -> OperationalForensicsReport {
    let mut items = Vec::new();
    for f in filings
        .iter()
        .filter(|f| (as_of - f.filing_date).num_days() <= 365)
    {
        for c in &f.items {
            if let Some(lbl) = material_8k_item_label(c) {
                items.push(Material8kItem {
                    accession_number: f.accession_number.clone(),
                    filing_date: f.filing_date,
                    item_code: c.trim().into(),
                    item_label: lbl.into(),
                    sec_url: f.sec_url.clone(),
                });
            }
        }
    }
    items.sort_by(|a, b| {
        b.filing_date
            .cmp(&a.filing_date)
            .then_with(|| a.item_code.cmp(&b.item_code))
    });

    let mut clusters = Vec::new();
    let gov_f: Vec<_> = filings
        .iter()
        .filter(|f| (as_of - f.filing_date).num_days() <= 240)
        .flat_map(|f| {
            f.items
                .iter()
                .filter(|c| matches!(c.trim(), "1.02" | "2.05" | "3.01" | "5.02"))
                .map(move |c| (f, c.as_str()))
        })
        .collect();
    let drift_r: Vec<_> = revisions
        .iter()
        .filter(|r| (as_of - r.detected_at.date_naive()).num_days() <= 240 && rev_drift(r))
        .collect();

    if !gov_f.is_empty() && !drift_r.is_empty() {
        let (mut sigs, mut fps, mut mn_d, mut mx_d): (
            Vec<_>,
            Vec<_>,
            Option<NaiveDate>,
            Option<NaiveDate>,
        ) = Default::default();
        for (f, c) in &gov_f {
            for r in &drift_r {
                let rd = r.detected_at.date_naive();
                if (f.filing_date - rd).num_days().abs() <= 90 {
                    let lbl = material_8k_item_label(c).unwrap_or("Material 8-K");
                    sigs.push(OperationalSignalEvidence {
                        source: format!("SEC 8-K Item {c}"),
                        date: f.filing_date,
                        summary: format!("{lbl} ({})", f.accession_number),
                    });
                    sigs.push(OperationalSignalEvidence {
                        source: format!("CT.gov {}", r.nct_id),
                        date: rd,
                        summary: r.summary.clone(),
                    });
                    mn_d =
                        Some(mn_d.map_or(f.filing_date.min(rd), |d| d.min(f.filing_date).min(rd)));
                    mx_d =
                        Some(mx_d.map_or(f.filing_date.max(rd), |d| d.max(f.filing_date).max(rd)));
                    fps.push(format!("{}:{c}:{}", f.accession_number, r.id));
                }
            }
        }
        if let (Some(ws), Some(we)) = (mn_d, mx_d)
            && (we - ws).num_days() <= 120
        {
            fps.sort();
            fps.dedup();
            sigs.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.source.cmp(&b.source)));
            sigs.dedup();
            clusters.push(mk_cl(GovernanceTrialDrift, High, "Governance / partner 8-K clustered with clinical trial drift".into(),
                format!("Detected {} governance/material 8-K item(s) within 90 days of material CT.gov protocol/status drift ({ws} to {we}).", gov_f.len()),
                fnv1a64_hex(&format!("gov_drift:{asset_id}:{}", fps.join("|"))), sigs, as_of));
        }
    }

    let push_evs: Vec<_> = revisions
        .iter()
        .flat_map(|r| {
            r.amendments
                .iter()
                .filter(|a| a.kind == PrimaryCompletionChanged)
                .filter_map(|a| {
                    let (o, n) = (
                        NaiveDate::parse_from_str(a.old_value.as_deref()?.trim(), "%Y-%m-%d")
                            .ok()?,
                        NaiveDate::parse_from_str(a.new_value.as_deref()?.trim(), "%Y-%m-%d")
                            .ok()?,
                    );
                    let d = (n - o).num_days();
                    (d > 0).then(|| (r.detected_at.date_naive(), r.nct_id.clone(), d))
                })
        })
        .collect();
    let tot_p: i64 = push_evs.iter().map(|(_, _, d)| *d).sum();
    if push_evs.len() >= 2 && tot_p >= 120 {
        let latest = push_evs.iter().map(|(d, _, _)| *d).max().unwrap_or(as_of);
        let shelf: Vec<_> = filings
            .iter()
            .filter(|f| f.category == Dilution && (f.filing_date - latest).num_days().abs() <= 120)
            .collect();
        if !shelf.is_empty() {
            let mut sigs: Vec<_> = push_evs
                .iter()
                .map(|(d, nct, dl)| OperationalSignalEvidence {
                    source: format!("CT.gov {nct}"),
                    date: *d,
                    summary: format!("Primary completion pushed +{dl}d"),
                })
                .collect();
            sigs.extend(shelf.iter().map(|sf| OperationalSignalEvidence {
                source: format!("SEC {}", sf.form_type),
                date: sf.filing_date,
                summary: format!("Dilution / shelf filing ({})", sf.accession_number),
            }));
            let (pn, sn) = (push_evs.len(), shelf.len());
            clusters.push(mk_cl(SerialSlippageShelf, pick(tot_p >= 180, High, Medium), format!("Serial trial slippage (+{tot_p}d) paired with dilution shelf"),
                format!("{pn} primary completion pushes totaling +{tot_p} days coincided with {sn} SEC dilution/shelf filing(s)."),
                fnv1a64_hex(&format!("slip_shelf:{asset_id}:{pn}:{tot_p}:{}", shelf[0].accession_number)), sigs, as_of));
        }
    }

    let imm = catalysts
        .iter()
        .filter(|c| {
            c.outcome == Upcoming
                && matches!(c.impact, CI::Binary | CI::High)
                && c.target_date >= as_of
                && (c.target_date - as_of).num_days() <= 180
        })
        .min_by_key(|c| c.target_date);
    if let (Some(cat), Some(rig), Some(own)) =
        (imm, compute_lead_trial_rigor(trials), fund_ownership)
        && rig.total < dec!(65)
    {
        let flee: Vec<_> = own
            .rows
            .iter()
            .filter(|f| {
                f.action == Exited
                    || (f.action == Trimmed && f.share_delta_pct.is_some_and(|p| p <= dec!(-25)))
            })
            .collect();
        if flee.len() >= 2 {
            let mut sigs: Vec<_> = flee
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
            let (du, fnm) = ((cat.target_date - as_of).num_days(), flee.len());
            sigs.push(OperationalSignalEvidence {
                source: "Catalyst & Rigor".into(),
                date: cat.target_date,
                summary: format!(
                    "{} in {du}d with lead trial rigor Grade {} ({}/100)",
                    cat.title, rig.grade, rig.total
                ),
            });
            clusters.push(mk_cl(SmartMoneyFlightWeakTrial, pick(fnm >= 3, High, Medium), format!("{fnm} specialist funds exiting/trimming into low-rigor readout"),
                format!("{fnm} tracked funds exited or trimmed ≥25% ahead of '{}' ({}) while lead trial rigor is Grade {} ({}/100).", cat.title, cat.date_label, rig.grade, rig.total),
                fnv1a64_hex(&format!("sm_flight:{asset_id}:{}:{fnm}", cat.id)), sigs, as_of));
        }
    }

    OperationalForensicsReport {
        asset_id,
        distress_level: clusters.iter().map(|c| c.severity).max(),
        clusters,
        recent_material_8k_items: items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::{FilingCategory, TrialAmendment, TrialAmendmentSeverity};
    use crate::engine::test_fixtures::ymd;
    use crate::ids::{ClinicalTrialId, TrialRevisionId};

    fn mk_f(aid: AssetId, form: &str, d: NaiveDate, items: Vec<&str>) -> SecFiling {
        SecFiling {
            asset_id: aid,
            accession_number: format!("0001-{form}-{d}"),
            form_type: form.into(),
            category: FilingCategory::from_form_type(form),
            filing_date: d,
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
        let aid = AssetId::new();
        let rep = detect_operational_convergence(
            aid,
            &[mk_f(aid, "8-K", ymd(2026, 5, 10), vec!["5.02"])],
            &[],
            &[],
            &[],
            None,
            ymd(2026, 6, 1),
        );
        assert!(
            rep.clusters.is_empty()
                && rep.distress_level.is_none()
                && rep.recent_material_8k_items.len() == 1
        );
    }

    #[test]
    fn governance_8k_plus_enrollment_cut_fires_high_cluster() {
        let aid = AssetId::new();
        let rev = TrialRevision {
            id: TrialRevisionId::new(),
            trial_id: ClinicalTrialId::new(),
            nct_id: "NCT05555555".into(),
            detected_at: ymd(2026, 5, 25).and_hms_opt(12, 0, 0).unwrap().and_utc(),
            summary: "Enrollment cut 300 -> 210".into(),
            amendments: vec![TrialAmendment {
                kind: EnrollmentChanged,
                field: "enrollment".into(),
                old_value: Some("300".into()),
                new_value: Some("210".into()),
                severity: TrialAmendmentSeverity::Critical,
                summary: "Enrollment cut".into(),
            }],
        };
        let rep = detect_operational_convergence(
            aid,
            &[mk_f(aid, "8-K", ymd(2026, 5, 10), vec!["5.02"])],
            &[],
            &[rev],
            &[],
            None,
            ymd(2026, 6, 1),
        );
        assert!(
            (rep.clusters.len(), rep.clusters[0].kind, rep.distress_level)
                == (1, GovernanceTrialDrift, Some(High))
        );
    }
}
