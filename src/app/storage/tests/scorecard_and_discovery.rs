use super::{sample_asset, store};
use chrono::{NaiveDate, Utc};
use rust_decimal::dec;

#[test]
fn scorecard_overrides_round_trip_and_delete() {
    use crate::domain::scorecard::{RuleStatus, ScorecardRuleKey, ScorecardRuleOverride};

    let store = store();
    let asset = sample_asset("VKTX", "NASDAQ");
    store.upsert_asset(&asset).unwrap();

    let now = Utc::now();
    let ov = ScorecardRuleOverride {
        asset_id: asset.id(),
        rule_key: ScorecardRuleKey::Rule2AcquirerValue,
        status_override: Some(RuleStatus::Pass),
        rationale: "Obesity bolt-on".into(),
        named_competitors: None,
        cross_moa_note: None,
        acquirer_fit_note: Some("LLY / NVO".into()),
        competing_p23_trial_count: None,
        updated_at: now,
    };
    store.upsert_scorecard_override(&ov).unwrap();

    let map = store.list_scorecard_overrides(asset.id()).unwrap();
    assert_eq!(map.len(), 1);
    assert_eq!(
        map[&ScorecardRuleKey::Rule2AcquirerValue].status_override,
        Some(RuleStatus::Pass)
    );
    assert_eq!(
        store.list_all_scorecard_overrides_grouped().unwrap().len(),
        1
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
    use crate::domain::discovery::{
        Discovery13dgFiling, DiscoveryCandidateState, DiscoveryStateKind, DiscoveryTrialInflection,
        TrialInflectionKind,
    };
    use crate::domain::funds::{FundCategory, TrackedFund};
    use crate::ids::TrackedFundId;

    let store = store();
    let now = Utc::now();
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

    // Candidate state
    let state = DiscoveryCandidateState {
        candidate_key: "ticker:GPCR".into(),
        ticker: Some("GPCR".into()),
        state: DiscoveryStateKind::Snoozed,
        snooze_until: Some(NaiveDate::from_ymd_opt(2027, 1, 15).unwrap()),
        reason: "Waiting for Phase 2b start".into(),
        updated_at: now,
    };
    store.upsert_discovery_candidate_state(&state).unwrap();
    let states = store.list_discovery_candidate_states().unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].candidate_key, "ticker:GPCR");
    assert_eq!(
        states[0].snooze_until,
        Some(NaiveDate::from_ymd_opt(2027, 1, 15).unwrap())
    );

    // 13D/13G filings cache
    let f = Discovery13dgFiling {
        accession_number: "0001346824-26-000123".into(),
        fund_id: fund.id,
        fund_short_name: fund.short_name.clone(),
        form_type: "SC 13G".into(),
        filing_date: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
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
            .list_discovery_13dg_filings(Some(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()))
            .unwrap()
            .len(),
        1
    );

    // Trial inflections cache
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
        start_date: Some(NaiveDate::from_ymd_opt(2025, 3, 1).unwrap()),
        primary_completion_date: Some(NaiveDate::from_ymd_opt(2027, 6, 15).unwrap()),
        allocation: Some("RANDOMIZED".into()),
        fetched_at: now,
    };
    assert_eq!(
        store.replace_discovery_trial_inflections(&[inf]).unwrap(),
        1
    );
    let trials = store.list_discovery_trial_inflections().unwrap();
    assert_eq!(trials.len(), 1);
    assert_eq!(trials[0].nct_id, "NCT06412345");

    assert!(
        store
            .delete_discovery_candidate_state("ticker:GPCR")
            .unwrap()
    );
    assert!(store.list_discovery_candidate_states().unwrap().is_empty());
}
