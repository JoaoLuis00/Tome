use super::{d, sample_asset, store};
use crate::domain::discovery::{
    Discovery13dgFiling, DiscoveryCandidateState, DiscoveryStateKind, DiscoveryTrialInflection,
    TrialInflectionKind,
};
use crate::domain::funds::{FundCategory, TrackedFund};
use crate::domain::scorecard::{RuleStatus, ScorecardRuleKey, ScorecardRuleOverride};
use crate::ids::TrackedFundId;
use chrono::Utc;
use rust_decimal::dec;

#[test]
fn scorecard_overrides_round_trip_and_delete() {
    let store = store();
    let asset = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&asset).unwrap();
    store
        .upsert_scorecard_override(&ScorecardRuleOverride {
            asset_id: asset.id(),
            rule_key: ScorecardRuleKey::Rule2AcquirerValue,
            status_override: Some(RuleStatus::Pass),
            rationale: "Obesity bolt-on".into(),
            named_competitors: None,
            cross_moa_note: None,
            acquirer_fit_note: Some("LLY / NVO".into()),
            competing_p23_trial_count: None,
            updated_at: Utc::now(),
        })
        .unwrap();
    let map = store.list_scorecard_overrides(asset.id()).unwrap();
    assert_eq!(
        (
            map.len(),
            map[&ScorecardRuleKey::Rule2AcquirerValue].status_override,
            store.list_all_scorecard_overrides_grouped().unwrap().len()
        ),
        (1, Some(RuleStatus::Pass), 1)
    );
    assert!(
        store
            .delete_scorecard_override(asset.id(), ScorecardRuleKey::Rule2AcquirerValue)
            .unwrap()
    );
    assert!(
        store
            .list_scorecard_overrides(asset.id())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn discovery_state_13dg_and_trial_inflections_round_trip() {
    let (store, now) = (store(), Utc::now());
    let fund = match store.get_tracked_fund_by_cik("0001346824").unwrap() {
        Some(existing) => existing,
        None => {
            let f = TrackedFund {
                id: TrackedFundId::new(),
                cik: "0001346824".into(),
                name: "RA Capital Management LP".into(),
                short_name: "RA Capital".into(),
                category: FundCategory::BiotechSpecialist,
                enabled: true,
                created_at: now,
            };
            store.create_tracked_fund(&f).unwrap();
            f
        }
    };

    store
        .upsert_discovery_candidate_state(&DiscoveryCandidateState {
            candidate_key: "ticker:GPCR".into(),
            ticker: Some("GPCR".into()),
            state: DiscoveryStateKind::Snoozed,
            snooze_until: Some(d(2027, 1, 15)),
            reason: "Waiting for Phase 2b start".into(),
            updated_at: now,
        })
        .unwrap();
    let states = store.list_discovery_candidate_states().unwrap();
    assert_eq!(
        (
            states.len(),
            states[0].candidate_key.as_str(),
            states[0].snooze_until
        ),
        (1, "ticker:GPCR", Some(d(2027, 1, 15)))
    );

    let f = Discovery13dgFiling {
        accession_number: "0001346824-26-000123".into(),
        fund_id: fund.id,
        fund_short_name: fund.short_name,
        form_type: "SC 13G".into(),
        filing_date: d(2026, 12, 12),
        subject_company: "Structure Therapeutics Inc.".into(),
        subject_cik: Some("0001888888".into()),
        cusip: Some("86366E106".into()),
        ticker: Some("GPCR".into()),
        ownership_pct: Some(dec!(7.4)),
        is_activist: false,
        sec_url: "https://www.sec.gov/Archives/edgar/data/1346824/example.htm".into(),
        fetched_at: now,
    };
    assert_eq!(store.upsert_discovery_13dg_batch(&[f]).unwrap(), 1);
    assert!(
        store
            .cached_discovery_13dg_accessions(fund.id)
            .unwrap()
            .contains("0001346824-26-000123")
    );
    assert_eq!(
        store
            .list_discovery_13dg_filings(Some(d(2026, 12, 1)))
            .unwrap()
            .len(),
        1
    );

    let inf = DiscoveryTrialInflection {
        nct_id: "NCT06412345".into(),
        brief_title: "ORIGIN-3 Phase 3 Atacicept".into(),
        sponsor_name: "Vera Therapeutics".into(),
        ticker: Some("VERA".into()),
        phase: "PHASE3".into(),
        overall_status: "ACTIVE_NOT_RECRUITING".into(),
        inflection_kind: TrialInflectionKind::PivotalWindow3To12m,
        conditions: vec!["IgAN".into()],
        interventions: vec!["atacicept".into()],
        enrollment: Some(250),
        start_date: Some(d(2025, 3, 1)),
        primary_completion_date: Some(d(2027, 6, 15)),
        allocation: Some("RANDOMIZED".into()),
        fetched_at: now,
    };
    assert_eq!(
        store.replace_discovery_trial_inflections(&[inf]).unwrap(),
        1
    );
    let trials = store.list_discovery_trial_inflections().unwrap();
    assert_eq!(
        (trials.len(), trials[0].nct_id.as_str()),
        (1, "NCT06412345")
    );
    assert!(
        store
            .delete_discovery_candidate_state("ticker:GPCR")
            .unwrap()
            && store.list_discovery_candidate_states().unwrap().is_empty()
    );
}
