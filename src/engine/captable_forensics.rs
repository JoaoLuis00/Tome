//! Phase 9C Feature #9: Apex Specialist Cap-Table Cornering Engine.
//!
//! 100% pure deterministic Rust, zero I/O, zero LLM. All share counts, ownership
//! percentages, prices, and scores use `rust_decimal::Decimal`.

use std::collections::BTreeSet;

use rust_decimal::Decimal;
use rust_decimal::dec;

use crate::domain::captable_forensics::{
    ApexSpecialistFund, ApexTier, CapTableCorneringReport, CapTableForensicsInput,
    CicRetention8kInput, CorneringAlert, CorneringAlertKind, CorneringAlertSeverity,
    CorneringScoreComponents, CorneringTier, ExecutiveRole, FinancingEventInput, FinancingQuality,
    FinancingQualityAssessment, SpecialistHoldingInput, TrueEconomicOwnership,
};

const HUNDRED: Decimal = dec!(100);
const ZERO: Decimal = Decimal::ZERO;

/// Returns the curated registry of 20 premier biotech specialist funds with
/// 10-digit zero-padded SEC CIKs, tier classifications, and scoring weights.
pub fn seeded_apex_specialists() -> Vec<ApexSpecialistFund> {
    vec![
        ApexSpecialistFund {
            cik: "0001263508".into(),
            name: "Baker Bros. Advisors LP".into(),
            short_name: "Baker Bros".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec![
                "baker bros".into(),
                "baker brothers".into(),
                "667, l.p.".into(),
            ],
        },
        ApexSpecialistFund {
            cik: "0001346824".into(),
            name: "RA Capital Management, L.P.".into(),
            short_name: "RA Capital".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["ra capital".into(), "ra capital healthcare".into()],
        },
        ApexSpecialistFund {
            cik: "0001055951".into(),
            name: "OrbiMed Advisors LLC".into(),
            short_name: "OrbiMed".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["orbimed".into()],
        },
        ApexSpecialistFund {
            cik: "0001224962".into(),
            name: "Perceptive Advisors LLC".into(),
            short_name: "Perceptive".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec![
                "perceptive advisors".into(),
                "perceptive life sciences".into(),
            ],
        },
        ApexSpecialistFund {
            cik: "0001587114".into(),
            name: "EcoR1 Capital, LLC".into(),
            short_name: "EcoR1".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["ecor1".into()],
        },
        ApexSpecialistFund {
            cik: "0001568820".into(),
            name: "Venrock Healthcare Capital Partners".into(),
            short_name: "Venrock Healthcare".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["venrock healthcare".into(), "vhcp management".into()],
        },
        ApexSpecialistFund {
            cik: "0001633313".into(),
            name: "Avoro Capital Advisors LLC".into(),
            short_name: "Avoro".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["avoro".into(), "venbio select".into()],
        },
        ApexSpecialistFund {
            cik: "0001493215".into(),
            name: "RTW Investments, LP".into(),
            short_name: "RTW".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["rtw investments".into(), "rtw master fund".into()],
        },
        ApexSpecialistFund {
            cik: "0001437352".into(),
            name: "Boxer Capital, LLC".into(),
            short_name: "Boxer Capital".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["boxer capital".into(), "boxer asset management".into()],
        },
        ApexSpecialistFund {
            cik: "0001583977".into(),
            name: "Cormorant Asset Management, LP".into(),
            short_name: "Cormorant".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["cormorant".into()],
        },
        ApexSpecialistFund {
            cik: "0001715061".into(),
            name: "Fairmount Funds Management LLC".into(),
            short_name: "Fairmount".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["fairmount funds".into(), "fairmount healthcare".into()],
        },
        ApexSpecialistFund {
            cik: "0001425738".into(),
            name: "Redmile Group, LLC".into(),
            short_name: "Redmile".into(),
            tier: ApexTier::Tier1Apex,
            weight: ApexTier::Tier1Apex.default_weight(),
            aliases: vec!["redmile".into()],
        },
        ApexSpecialistFund {
            cik: "0001843230".into(),
            name: "Deep Track Capital, LP".into(),
            short_name: "Deep Track".into(),
            tier: ApexTier::Tier2Specialist,
            weight: ApexTier::Tier2Specialist.default_weight(),
            aliases: vec!["deep track".into()],
        },
        ApexSpecialistFund {
            cik: "0001164833".into(),
            name: "Tang Capital Management, LLC".into(),
            short_name: "Tang Capital".into(),
            tier: ApexTier::Tier2Specialist,
            weight: ApexTier::Tier2Specialist.default_weight(),
            aliases: vec!["tang capital".into()],
        },
        ApexSpecialistFund {
            cik: "0001857463".into(),
            name: "Paradigm BioCapital Advisors LP".into(),
            short_name: "Paradigm BioCapital".into(),
            tier: ApexTier::Tier2Specialist,
            weight: ApexTier::Tier2Specialist.default_weight(),
            aliases: vec!["paradigm biocapital".into()],
        },
        ApexSpecialistFund {
            cik: "0001855497".into(),
            name: "TCG Crossover Management, LLC".into(),
            short_name: "TCG Crossover".into(),
            tier: ApexTier::Tier2Specialist,
            weight: ApexTier::Tier2Specialist.default_weight(),
            aliases: vec!["tcg crossover".into(), "tcg x".into()],
        },
        ApexSpecialistFund {
            cik: "0001569349".into(),
            name: "Foresite Capital Management, LLC".into(),
            short_name: "Foresite".into(),
            tier: ApexTier::Tier2Specialist,
            weight: ApexTier::Tier2Specialist.default_weight(),
            aliases: vec!["foresite capital".into()],
        },
        ApexSpecialistFund {
            cik: "0001744019".into(),
            name: "Samsara BioCapital, LLC".into(),
            short_name: "Samsara".into(),
            tier: ApexTier::Tier2Specialist,
            weight: ApexTier::Tier2Specialist.default_weight(),
            aliases: vec!["samsara biocapital".into(), "samsara".into()],
        },
        ApexSpecialistFund {
            cik: "0001701470".into(),
            name: "Bain Capital Life Sciences Investors, LLC".into(),
            short_name: "Bain Capital Life Sciences".into(),
            tier: ApexTier::Tier2Specialist,
            weight: ApexTier::Tier2Specialist.default_weight(),
            aliases: vec!["bain capital life sciences".into(), "bcls".into()],
        },
        ApexSpecialistFund {
            cik: "0001056807".into(),
            name: "BVF Inc.".into(),
            short_name: "BVF".into(),
            tier: ApexTier::Tier2Specialist,
            weight: ApexTier::Tier2Specialist.default_weight(),
            aliases: vec!["bvf partners".into(), "biotechnology value fund".into()],
        },
    ]
}

fn normalize_cik_digits(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let stripped = trimmed.trim_start_matches('0');
    let digits = if stripped.is_empty() { "0" } else { stripped };
    if digits.len() > 10 {
        return None;
    }
    Some(format!("{digits:0>10}"))
}

/// Matches a fund against the curated Apex Specialist registry by SEC CIK
/// (exact 10-digit normalized match) or by case-insensitive name/alias match.
pub fn match_apex_specialist(cik: Option<&str>, name: &str) -> Option<ApexSpecialistFund> {
    let registry = seeded_apex_specialists();

    if let Some(raw_cik) = cik
        && let Some(norm_cik) = normalize_cik_digits(raw_cik)
        && let Some(found) = registry.iter().find(|f| f.cik == norm_cik)
    {
        return Some(found.clone());
    }

    // Also allow callers to pass a raw CIK string in the `name` field (e.g. `participating_funds`).
    if let Some(norm_cik) = normalize_cik_digits(name)
        && let Some(found) = registry.iter().find(|f| f.cik == norm_cik)
    {
        return Some(found.clone());
    }

    let needle = name.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }

    for fund in registry {
        let short_lower = fund.short_name.to_ascii_lowercase();
        let full_lower = fund.name.to_ascii_lowercase();
        if needle == short_lower
            || needle == full_lower
            || needle.contains(&short_lower)
            || fund.aliases.iter().any(|a| needle.contains(a.as_str()))
        {
            return Some(fund);
        }
    }

    None
}

fn checked_pct(numerator: Decimal, denominator: Decimal) -> Decimal {
    if denominator <= ZERO || numerator <= ZERO {
        return ZERO;
    }
    numerator
        .checked_div(denominator)
        .and_then(|r| r.checked_mul(HUNDRED))
        .map(|p| p.round_dp(2))
        .unwrap_or(ZERO)
}

/// Computes true economic ownership for a single holder, unpacking 4.99% / 9.99% / 19.99%
/// beneficial ownership blocker caps on pre-funded warrants and convertible preferred shares.
///
/// Uses `basic_shares_outstanding + holder_pre_funded + holder_convertible_preferred` as the
/// pro-forma denominator for this standalone calculation.
pub fn compute_true_economic_ownership(
    holding: &SpecialistHoldingInput,
    basic_shares_outstanding: Decimal,
) -> TrueEconomicOwnership {
    let holder_issuable = holding.pre_funded_warrant_shares.max(ZERO)
        + holding.convertible_preferred_shares.max(ZERO);
    compute_true_economic_ownership_with_total_overhang(
        holding,
        basic_shares_outstanding,
        holder_issuable,
    )
}

/// Computes true economic ownership using a shared cap-table-wide issuable overhang denominator
/// (`basic_shares_outstanding + total_issuable_overhang_shares`), ensuring ownership percentages
/// across multiple simultaneous holders remain additive and never exceed 100%.
pub fn compute_true_economic_ownership_with_total_overhang(
    holding: &SpecialistHoldingInput,
    basic_shares_outstanding: Decimal,
    total_issuable_overhang_shares: Decimal,
) -> TrueEconomicOwnership {
    let matched = match_apex_specialist(holding.cik.as_deref(), &holding.fund_name);

    let common = holding.common_shares.max(ZERO);
    let pre_funded = holding.pre_funded_warrant_shares.max(ZERO);
    let convertible = holding.convertible_preferred_shares.max(ZERO);
    let standard_warrants = holding.standard_warrant_shares.max(ZERO);

    let total_economic_shares = common + pre_funded + convertible;
    let fully_diluted_economic_shares = total_economic_shares + standard_warrants;

    let basic = basic_shares_outstanding.max(ZERO);
    let holder_issuable = pre_funded + convertible;
    let effective_overhang = total_issuable_overhang_shares.max(holder_issuable);
    let pro_forma_denominator = basic + effective_overhang;

    let true_economic_ownership_pct = checked_pct(total_economic_shares, pro_forma_denominator);

    let blocker_cap_pct = holding.blocker_cap.map(|b| b.pct());

    let reported_beneficial_pct = if let Some(explicit) = holding.reported_beneficial_pct {
        explicit.max(ZERO).round_dp(2)
    } else if let Some(cap) = blocker_cap_pct {
        // Under a beneficial ownership blocker, common shares already owned count fully,
        // while pre-funded warrants & convertibles are exercisable only up to `cap`.
        let common_pct = checked_pct(common, basic);
        let uncapped_single_holder_pct =
            checked_pct(total_economic_shares, basic + holder_issuable);
        if common_pct >= cap {
            common_pct
        } else {
            uncapped_single_holder_pct.min(cap).round_dp(2)
        }
    } else {
        true_economic_ownership_pct
    };

    let hidden_economic_overhang_pct = (true_economic_ownership_pct - reported_beneficial_pct)
        .max(ZERO)
        .round_dp(2);

    let blocker_cap_detected = (blocker_cap_pct.is_some() || holder_issuable > ZERO)
        && hidden_economic_overhang_pct > ZERO;

    TrueEconomicOwnership {
        fund_name: holding.fund_name.clone(),
        matched_apex_fund: matched.as_ref().map(|f| f.short_name.clone()),
        apex_tier: matched.as_ref().map(|f| f.tier),
        apex_weight: matched.as_ref().map(|f| f.weight).unwrap_or(ZERO),
        common_shares: common,
        pre_funded_warrant_shares: pre_funded,
        convertible_preferred_shares: convertible,
        standard_warrant_shares: standard_warrants,
        total_economic_shares,
        fully_diluted_economic_shares,
        blocker_cap_pct,
        reported_beneficial_pct,
        true_economic_ownership_pct,
        hidden_economic_overhang_pct,
        blocker_cap_detected,
    }
}

/// Classifies an equity financing into `ApexZeroWarrantPremiumPipe`, `CleanFollowOn`,
/// `NeutralOffering`, or `ToxicWarrantOverhang` based on pricing vs. prior close,
/// kicker warrant coverage, and Apex specialist participation.
pub fn evaluate_financing_quality(event: &FinancingEventInput) -> FinancingQualityAssessment {
    let discount_or_premium_pct = if event.prior_close_price > ZERO {
        ((event.offering_price - event.prior_close_price) / event.prior_close_price * HUNDRED)
            .round_dp(2)
    } else {
        ZERO
    };

    let warrant_cov = if event.pre_funded_warrant_only && event.warrant_coverage_pct <= ZERO {
        ZERO
    } else {
        event.warrant_coverage_pct.max(ZERO).round_dp(2)
    };

    let mut seen_apex = BTreeSet::new();
    let mut apex_participants = Vec::new();
    for raw in &event.participating_funds {
        if let Some(fund) = match_apex_specialist(None, raw)
            && seen_apex.insert(fund.cik.clone())
        {
            apex_participants.push(fund.short_name);
        }
    }
    let apex_participant_count = apex_participants.len();

    let (quality, score_delta, rationale) = if warrant_cov >= dec!(50)
        || (warrant_cov > ZERO && discount_or_premium_pct <= dec!(-15))
        || discount_or_premium_pct <= dec!(-25)
    {
        (
            FinancingQuality::ToxicWarrantOverhang,
            dec!(-20),
            format!(
                "Toxic/dilutive financing: {discount_or_premium_pct}% vs prior close with {warrant_cov}% kicker warrant coverage"
            ),
        )
    } else if warrant_cov == ZERO && discount_or_premium_pct >= ZERO && apex_participant_count >= 1
    {
        (
            FinancingQuality::ApexZeroWarrantPremiumPipe,
            dec!(15),
            format!(
                "Zero-warrant at-market/premium PIPE ({discount_or_premium_pct}% vs prior close) backed by {apex_participant_count} Apex specialist(s): {}",
                apex_participants.join(", ")
            ),
        )
    } else if warrant_cov == ZERO && discount_or_premium_pct > dec!(-15) {
        (
            FinancingQuality::CleanFollowOn,
            dec!(6),
            format!(
                "Clean zero-warrant institutional offering ({discount_or_premium_pct}% vs prior close)"
            ),
        )
    } else {
        (
            FinancingQuality::NeutralOffering,
            ZERO,
            format!(
                "Neutral offering ({discount_or_premium_pct}% vs prior close, {warrant_cov}% warrant coverage)"
            ),
        )
    };

    FinancingQualityAssessment {
        filing_date: event.filing_date,
        form_type: event.form_type.clone(),
        quality,
        discount_or_premium_pct,
        warrant_coverage_pct: warrant_cov,
        apex_participants,
        apex_participant_count,
        score_delta,
        rationale,
    }
}

/// Evaluates full cap-table cornering across specialist holdings (with blocker warrant
/// unpacking), financing quality, non-10b5-1 executive Form 4 buys, and CIC/retention 8-K
/// signals. Returns a deterministic 0–100 `cornering_score`, `CorneringTier`, and structured alerts.
pub fn evaluate_captable_cornering(input: &CapTableForensicsInput) -> CapTableCorneringReport {
    let total_issuable_overhang: Decimal = input
        .holdings
        .iter()
        .map(|h| h.pre_funded_warrant_shares.max(ZERO) + h.convertible_preferred_shares.max(ZERO))
        .sum();

    let ownership_breakdown: Vec<TrueEconomicOwnership> = input
        .holdings
        .iter()
        .map(|h| {
            compute_true_economic_ownership_with_total_overhang(
                h,
                input.basic_shares_outstanding,
                total_issuable_overhang,
            )
        })
        .collect();

    // Aggregate unique Apex specialists so duplicate filings for the same fund don't double-count.
    let mut seen_apex_names = BTreeSet::new();
    let mut apex_fund_count: usize = 0;
    let mut tier1_apex_count: usize = 0;
    let mut weighted_apex_sum = ZERO;
    let mut total_reported_apex_pct = ZERO;
    let mut total_true_economic_apex_pct = ZERO;
    let mut total_hidden_overhang_pct = ZERO;

    for row in &ownership_breakdown {
        if let Some(ref apex_short) = row.matched_apex_fund
            && row.total_economic_shares > ZERO
        {
            total_reported_apex_pct += row.reported_beneficial_pct;
            total_true_economic_apex_pct += row.true_economic_ownership_pct;
            total_hidden_overhang_pct += row.hidden_economic_overhang_pct;

            if seen_apex_names.insert(apex_short.clone()) {
                apex_fund_count += 1;
                weighted_apex_sum += row.apex_weight;
                if row.apex_tier == Some(ApexTier::Tier1Apex) {
                    tier1_apex_count += 1;
                }
            }
        }
    }

    total_reported_apex_pct = total_reported_apex_pct.min(HUNDRED).round_dp(2);
    total_true_economic_apex_pct = total_true_economic_apex_pct.min(HUNDRED).round_dp(2);
    total_hidden_overhang_pct = total_hidden_overhang_pct.round_dp(2);

    let mut alerts = Vec::new();

    // 1. Multi-Apex Clustering Score (0..35)
    let cluster_bonus = if tier1_apex_count >= 3 {
        dec!(8)
    } else if apex_fund_count >= 3 {
        dec!(4)
    } else {
        ZERO
    };
    let cluster_score = (weighted_apex_sum * dec!(9) + cluster_bonus)
        .min(dec!(35))
        .round_dp(2);

    if tier1_apex_count >= 3 || (apex_fund_count >= 3 && total_true_economic_apex_pct >= dec!(25)) {
        alerts.push(CorneringAlert {
            kind: CorneringAlertKind::MultiApexCluster,
            severity: CorneringAlertSeverity::High,
            title: format!(
                "Multi-Apex Cluster: {apex_fund_count} specialists ({tier1_apex_count} Tier-1)"
            ),
            detail: format!(
                "{apex_fund_count} Apex biotech specialists hold {total_true_economic_apex_pct}% true economic ownership (reported: {total_reported_apex_pct}%)."
            ),
        });
    }

    // 2. True Economic Float Cornered Score (0..30)
    let economic_float_score = total_true_economic_apex_pct.min(dec!(30)).round_dp(2);

    // 3. Hidden Blocker Overhang Bonus (0..10)
    let blocker_overhang_bonus = if total_hidden_overhang_pct > ZERO {
        (total_hidden_overhang_pct / dec!(2))
            .min(dec!(10))
            .round_dp(2)
    } else {
        ZERO
    };

    if total_hidden_overhang_pct >= dec!(5) {
        alerts.push(CorneringAlert {
            kind: CorneringAlertKind::HiddenBlockerOverhang,
            severity: if total_hidden_overhang_pct >= dec!(10) {
                CorneringAlertSeverity::High
            } else {
                CorneringAlertSeverity::Medium
            },
            title: format!("Hidden Blocker Overhang: +{total_hidden_overhang_pct}%"),
            detail: format!(
                "Pre-funded warrants / convertibles behind beneficial ownership blockers conceal {total_hidden_overhang_pct}% additional Apex economic ownership."
            ),
        });
    }

    // 4. Financing Quality Delta (-25..+15)
    let financing_assessments: Vec<FinancingQualityAssessment> = input
        .financings
        .iter()
        .map(evaluate_financing_quality)
        .collect();

    let raw_financing_delta: Decimal = financing_assessments.iter().map(|f| f.score_delta).sum();
    let financing_score_delta = raw_financing_delta.clamp(dec!(-25), dec!(15)).round_dp(2);

    for assessment in &financing_assessments {
        match assessment.quality {
            FinancingQuality::ApexZeroWarrantPremiumPipe => {
                alerts.push(CorneringAlert {
                    kind: CorneringAlertKind::ApexZeroWarrantPremiumPipe,
                    severity: CorneringAlertSeverity::High,
                    title: format!(
                        "Apex Zero-Warrant Premium PIPE ({})",
                        assessment.filing_date
                    ),
                    detail: assessment.rationale.clone(),
                });
            }
            FinancingQuality::ToxicWarrantOverhang => {
                alerts.push(CorneringAlert {
                    kind: CorneringAlertKind::ToxicWarrantOverhang,
                    severity: CorneringAlertSeverity::High,
                    title: format!("Toxic Warrant Overhang ({})", assessment.filing_date),
                    detail: assessment.rationale.clone(),
                });
            }
            _ => {}
        }
    }

    // 5. Non-10b5-1 Executive Open-Market Form 4 Buy Bonus (0..15)
    let mut qualifying_executive_buys = Vec::new();
    let mut raw_exec_bonus = ZERO;
    for buy in &input.insider_buys {
        let effective_val = if buy.total_value_usd > ZERO {
            buy.total_value_usd
        } else {
            (buy.shares_purchased.max(ZERO) * buy.price_per_share.max(ZERO)).round_dp(2)
        };
        if !buy.is_open_market_purchase || buy.is_10b5_1_plan || effective_val <= ZERO {
            continue;
        }
        let mut normalized = buy.clone();
        normalized.total_value_usd = effective_val;
        qualifying_executive_buys.push(normalized);

        let pts = match buy.role {
            ExecutiveRole::Cmo | ExecutiveRole::Cso => dec!(8),
            ExecutiveRole::Ceo => dec!(6),
            ExecutiveRole::Cfo | ExecutiveRole::BoardDirector | ExecutiveRole::OtherOfficer => {
                dec!(3)
            }
        };
        raw_exec_bonus += pts;
    }
    let executive_buy_bonus = raw_exec_bonus.min(dec!(15)).round_dp(2);

    if !qualifying_executive_buys.is_empty() {
        let high_signal = qualifying_executive_buys
            .iter()
            .any(|b| b.role.is_scientific_or_chief_exec());
        let total_buy_usd: Decimal = qualifying_executive_buys
            .iter()
            .map(|b| b.total_value_usd)
            .sum();
        alerts.push(CorneringAlert {
            kind: CorneringAlertKind::Non10b51ExecutiveOpenMarketBuy,
            severity: if high_signal {
                CorneringAlertSeverity::High
            } else {
                CorneringAlertSeverity::Medium
            },
            title: format!(
                "{} Non-10b5-1 Executive Open-Market Buy(s)",
                qualifying_executive_buys.len()
            ),
            detail: format!(
                "Discretionary open-market Form 4 purchases totaling ${total_buy_usd} outside Rule 10b5-1 plans."
            ),
        });
    }

    // 6. Change-in-Control (CIC) / Executive Retention 8-K Bonus (0..10)
    let qualifying_cic_events: Vec<CicRetention8kInput> = input
        .cic_8k_events
        .iter()
        .filter(|e| e.has_item_502 && e.is_cic_or_retention_agreement)
        .cloned()
        .collect();

    let cic_8k_bonus = if qualifying_cic_events.is_empty() {
        ZERO
    } else {
        let any_accelerated = qualifying_cic_events
            .iter()
            .any(|e| e.accelerated_vesting_on_cic);
        if any_accelerated { dec!(10) } else { dec!(6) }
    };

    if !qualifying_cic_events.is_empty() {
        let any_accelerated = qualifying_cic_events
            .iter()
            .any(|e| e.accelerated_vesting_on_cic);
        alerts.push(CorneringAlert {
            kind: CorneringAlertKind::CicRetention8kSignal,
            severity: if any_accelerated {
                CorneringAlertSeverity::High
            } else {
                CorneringAlertSeverity::Medium
            },
            title: format!(
                "8-K Item 5.02 CIC / Retention Signal ({} filing(s))",
                qualifying_cic_events.len()
            ),
            detail: if any_accelerated {
                "Executive retention / Change-in-Control agreement with accelerated vesting detected in 8-K Item 5.02.".into()
            } else {
                "Executive retention / Change-in-Control agreement detected in 8-K Item 5.02.".into()
            },
        });
    }

    let raw_total = cluster_score
        + economic_float_score
        + blocker_overhang_bonus
        + financing_score_delta
        + executive_buy_bonus
        + cic_8k_bonus;
    let cornering_score = raw_total.clamp(ZERO, HUNDRED).round_dp(2);

    let tier = classify_cornering_tier(cornering_score);

    CapTableCorneringReport {
        ticker: input.ticker.clone(),
        cornering_score,
        tier,
        apex_fund_count,
        tier1_apex_count,
        total_reported_apex_pct,
        total_true_economic_apex_pct,
        total_hidden_overhang_pct,
        ownership_breakdown,
        financing_assessments,
        qualifying_executive_buys,
        qualifying_cic_events,
        alerts,
        score_components: CorneringScoreComponents {
            cluster_score,
            economic_float_score,
            blocker_overhang_bonus,
            financing_score_delta,
            executive_buy_bonus,
            cic_8k_bonus,
        },
    }
}

fn classify_cornering_tier(score: Decimal) -> CorneringTier {
    if score >= dec!(75) {
        CorneringTier::ApexCornered
    } else if score >= dec!(55) {
        CorneringTier::HighConvictionCluster
    } else if score >= dec!(35) {
        CorneringTier::EmergingSpecialistInterest
    } else if score >= dec!(15) {
        CorneringTier::Neutral
    } else {
        CorneringTier::DilutiveOverhang
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::NaiveDate;
    use rust_decimal::dec;

    use super::*;
    use crate::domain::captable_forensics::{BlockerCap, InsiderBuyInput};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn seeded_apex_registry_has_20_unique_valid_funds() {
        let funds = seeded_apex_specialists();
        assert_eq!(funds.len(), 20);

        let mut ciks = HashSet::new();
        for f in &funds {
            assert_eq!(
                f.cik.len(),
                10,
                "CIK must be 10-digit zero-padded: {}",
                f.cik
            );
            assert!(f.cik.chars().all(|c| c.is_ascii_digit()));
            assert!(ciks.insert(f.cik.clone()), "duplicate CIK {}", f.cik);
            assert!(f.weight > Decimal::ZERO);
        }

        // Verify CIK lookup (both padded and unpadded) and alias lookup.
        let baker = match_apex_specialist(Some("1263508"), "Unknown Entity").unwrap();
        assert_eq!(baker.short_name, "Baker Bros");
        assert_eq!(baker.tier, ApexTier::Tier1Apex);

        let avoro = match_apex_specialist(None, "venBio Select Advisor LLC").unwrap();
        assert_eq!(avoro.short_name, "Avoro");

        let bvf = match_apex_specialist(None, "Biotechnology Value Fund, L.P.").unwrap();
        assert_eq!(bvf.short_name, "BVF");
        assert_eq!(bvf.tier, ApexTier::Tier2Specialist);

        assert!(match_apex_specialist(None, "Generic Index Fund LLC").is_none());
    }

    #[test]
    fn blocker_warrant_math_unpacks_999_and_499_caps() {
        // 50M basic shares. Baker Bros owns 5M common + 10M pre-funded warrants + 5M convertible preferred
        // behind a 9.99% blocker.
        let baker_holding = SpecialistHoldingInput {
            fund_name: "Baker Bros. Advisors LP".into(),
            cik: Some("0001263508".into()),
            reported_form: "SC 13G/A".into(),
            filing_date: Some(d(2026, 2, 14)),
            common_shares: dec!(5_000_000),
            pre_funded_warrant_shares: dec!(10_000_000),
            convertible_preferred_shares: dec!(5_000_000),
            standard_warrant_shares: dec!(1_000_000),
            blocker_cap: Some(BlockerCap::Cap999),
            reported_beneficial_pct: Some(dec!(9.99)),
        };

        let res = compute_true_economic_ownership(&baker_holding, dec!(50_000_000));
        assert_eq!(res.matched_apex_fund.as_deref(), Some("Baker Bros"));
        assert_eq!(res.total_economic_shares, dec!(20_000_000));
        assert_eq!(res.fully_diluted_economic_shares, dec!(21_000_000));
        // 20M / (50M + 15M) = 30.7692...% -> 30.77%
        assert_eq!(res.true_economic_ownership_pct, dec!(30.77));
        assert_eq!(res.reported_beneficial_pct, dec!(9.99));
        assert_eq!(res.hidden_economic_overhang_pct, dec!(20.78));
        assert!(res.blocker_cap_detected);

        // 4.99% blocker without explicit reported_beneficial_pct infers cap at 4.99%.
        let ra_holding = SpecialistHoldingInput {
            fund_name: "RA Capital Management, L.P.".into(),
            cik: None,
            reported_form: "SC 13G".into(),
            filing_date: Some(d(2026, 2, 14)),
            common_shares: dec!(2_000_000),
            pre_funded_warrant_shares: dec!(8_000_000),
            convertible_preferred_shares: Decimal::ZERO,
            standard_warrant_shares: Decimal::ZERO,
            blocker_cap: Some(BlockerCap::Cap499),
            reported_beneficial_pct: None,
        };
        let ra_res = compute_true_economic_ownership(&ra_holding, dec!(50_000_000));
        assert_eq!(ra_res.reported_beneficial_pct, dec!(4.99));
        // 10M / 58M = 17.24%
        assert_eq!(ra_res.true_economic_ownership_pct, dec!(17.24));
        assert_eq!(ra_res.hidden_economic_overhang_pct, dec!(12.25));
        assert!(ra_res.blocker_cap_detected);
    }

    #[test]
    fn financing_quality_classifies_all_four_regimes() {
        // 1. Apex Zero-Warrant Premium PIPE
        let pipe = FinancingEventInput {
            filing_date: d(2026, 3, 10),
            form_type: "8-K".into(),
            offering_price: dec!(14.50),
            prior_close_price: dec!(13.00),
            gross_proceeds_usd: Some(dec!(150_000_000)),
            warrant_coverage_pct: Decimal::ZERO,
            pre_funded_warrant_only: true,
            participating_funds: vec!["RA Capital".into(), "Baker Bros".into()],
            accession_number: None,
        };
        let a_pipe = evaluate_financing_quality(&pipe);
        assert_eq!(a_pipe.quality, FinancingQuality::ApexZeroWarrantPremiumPipe);
        assert_eq!(a_pipe.discount_or_premium_pct, dec!(11.54));
        assert_eq!(a_pipe.apex_participant_count, 2);
        assert_eq!(a_pipe.score_delta, dec!(15));

        // 2. Clean Follow-On (zero warrants, modest -7.5% discount)
        let clean = FinancingEventInput {
            filing_date: d(2026, 3, 12),
            form_type: "424B5".into(),
            offering_price: dec!(18.50),
            prior_close_price: dec!(20.00),
            gross_proceeds_usd: Some(dec!(200_000_000)),
            warrant_coverage_pct: Decimal::ZERO,
            pre_funded_warrant_only: false,
            participating_funds: vec![],
            accession_number: None,
        };
        let a_clean = evaluate_financing_quality(&clean);
        assert_eq!(a_clean.quality, FinancingQuality::CleanFollowOn);
        assert_eq!(a_clean.discount_or_premium_pct, dec!(-7.50));
        assert_eq!(a_clean.score_delta, dec!(6));

        // 3. Neutral Offering (25% warrant coverage, -5% discount)
        let neutral = FinancingEventInput {
            filing_date: d(2026, 3, 15),
            form_type: "424B5".into(),
            offering_price: dec!(9.50),
            prior_close_price: dec!(10.00),
            gross_proceeds_usd: None,
            warrant_coverage_pct: dec!(25),
            pre_funded_warrant_only: false,
            participating_funds: vec![],
            accession_number: None,
        };
        let a_neutral = evaluate_financing_quality(&neutral);
        assert_eq!(a_neutral.quality, FinancingQuality::NeutralOffering);
        assert_eq!(a_neutral.score_delta, Decimal::ZERO);

        // 4. Toxic Warrant Overhang (100% warrant coverage)
        let toxic = FinancingEventInput {
            filing_date: d(2026, 3, 20),
            form_type: "424B5".into(),
            offering_price: dec!(4.00),
            prior_close_price: dec!(5.00),
            gross_proceeds_usd: Some(dec!(25_000_000)),
            warrant_coverage_pct: dec!(100),
            pre_funded_warrant_only: false,
            participating_funds: vec![],
            accession_number: None,
        };
        let a_toxic = evaluate_financing_quality(&toxic);
        assert_eq!(a_toxic.quality, FinancingQuality::ToxicWarrantOverhang);
        assert_eq!(a_toxic.score_delta, dec!(-20));
    }

    #[test]
    fn multi_apex_cornering_with_cmo_buy_and_cic_8k_hits_apex_cornered() {
        let input = CapTableForensicsInput {
            ticker: "BIOX".into(),
            basic_shares_outstanding: dec!(40_000_000),
            holdings: vec![
                SpecialistHoldingInput {
                    fund_name: "Baker Bros. Advisors LP".into(),
                    cik: Some("0001263508".into()),
                    reported_form: "SC 13G/A".into(),
                    filing_date: Some(d(2026, 2, 14)),
                    common_shares: dec!(3_900_000),
                    pre_funded_warrant_shares: dec!(4_100_000),
                    convertible_preferred_shares: Decimal::ZERO,
                    standard_warrant_shares: Decimal::ZERO,
                    blocker_cap: Some(BlockerCap::Cap999),
                    reported_beneficial_pct: Some(dec!(9.99)),
                },
                SpecialistHoldingInput {
                    fund_name: "RA Capital Management, L.P.".into(),
                    cik: Some("0001346824".into()),
                    reported_form: "SC 13G".into(),
                    filing_date: Some(d(2026, 2, 14)),
                    common_shares: dec!(3_500_000),
                    pre_funded_warrant_shares: dec!(3_500_000),
                    convertible_preferred_shares: Decimal::ZERO,
                    standard_warrant_shares: Decimal::ZERO,
                    blocker_cap: Some(BlockerCap::Cap999),
                    reported_beneficial_pct: Some(dec!(9.99)),
                },
                SpecialistHoldingInput {
                    fund_name: "EcoR1 Capital, LLC".into(),
                    cik: Some("0001587114".into()),
                    reported_form: "SC 13G".into(),
                    filing_date: Some(d(2026, 2, 14)),
                    common_shares: dec!(2_000_000),
                    pre_funded_warrant_shares: dec!(2_400_000),
                    convertible_preferred_shares: Decimal::ZERO,
                    standard_warrant_shares: Decimal::ZERO,
                    blocker_cap: Some(BlockerCap::Cap499),
                    reported_beneficial_pct: Some(dec!(4.99)),
                },
            ],
            financings: vec![FinancingEventInput {
                filing_date: d(2026, 1, 20),
                form_type: "8-K".into(),
                offering_price: dec!(22.00),
                prior_close_price: dec!(20.00),
                gross_proceeds_usd: Some(dec!(180_000_000)),
                warrant_coverage_pct: Decimal::ZERO,
                pre_funded_warrant_only: true,
                participating_funds: vec!["Baker Bros".into(), "EcoR1".into()],
                accession_number: Some("0001193125-26-012345".into()),
            }],
            insider_buys: vec![
                // Qualifying non-10b5-1 CMO open-market buy
                InsiderBuyInput {
                    filing_date: d(2026, 3, 2),
                    insider_name: "Dr. Elena Vance".into(),
                    role: ExecutiveRole::Cmo,
                    shares_purchased: dec!(15_000),
                    price_per_share: dec!(21.00),
                    total_value_usd: Decimal::ZERO, // computed automatically
                    is_10b5_1_plan: false,
                    is_open_market_purchase: true,
                    accession_number: Some("0001209191-26-000111".into()),
                },
                // Scheduled 10b5-1 buy — must be ignored!
                InsiderBuyInput {
                    filing_date: d(2026, 3, 3),
                    insider_name: "John Smith".into(),
                    role: ExecutiveRole::Ceo,
                    shares_purchased: dec!(5_000),
                    price_per_share: dec!(21.50),
                    total_value_usd: dec!(107_500),
                    is_10b5_1_plan: true,
                    is_open_market_purchase: true,
                    accession_number: None,
                },
            ],
            cic_8k_events: vec![CicRetention8kInput {
                filing_date: d(2026, 3, 18),
                accession_number: "0001193125-26-099999".into(),
                has_item_502: true,
                is_cic_or_retention_agreement: true,
                accelerated_vesting_on_cic: true,
                covered_roles: vec![ExecutiveRole::Ceo, ExecutiveRole::Cmo],
                summary: "Amended executive CIC retention agreements with 100% single/double-trigger acceleration.".into(),
            }],
        };

        let report = evaluate_captable_cornering(&input);
        assert_eq!(report.apex_fund_count, 3);
        assert_eq!(report.tier1_apex_count, 3);
        // Pro-forma shares = 40M + 4.1M + 3.5M + 2.4M = 50M.
        // Total Apex economic shares = 8M + 7M + 4.4M = 19.4M -> 38.80% true economic ownership!
        assert_eq!(report.total_true_economic_apex_pct, dec!(38.80));
        assert_eq!(report.total_reported_apex_pct, dec!(24.97));
        assert_eq!(report.total_hidden_overhang_pct, dec!(13.83));
        assert_eq!(report.qualifying_executive_buys.len(), 1);
        assert_eq!(
            report.qualifying_executive_buys[0].total_value_usd,
            dec!(315_000.00)
        );
        assert_eq!(report.qualifying_cic_events.len(), 1);
        assert_eq!(report.score_components.cluster_score, dec!(35));
        assert_eq!(report.score_components.economic_float_score, dec!(30));
        assert_eq!(report.score_components.blocker_overhang_bonus, dec!(6.92));
        assert_eq!(report.score_components.financing_score_delta, dec!(15));
        assert_eq!(report.score_components.executive_buy_bonus, dec!(8));
        assert_eq!(report.score_components.cic_8k_bonus, dec!(10));
        // Raw sum 104.92 clamped to 100.00
        assert_eq!(report.cornering_score, dec!(100));
        assert_eq!(report.tier, CorneringTier::ApexCornered);
        assert!(
            report
                .alerts
                .iter()
                .any(|a| a.kind == CorneringAlertKind::MultiApexCluster)
        );
        assert!(
            report
                .alerts
                .iter()
                .any(|a| a.kind == CorneringAlertKind::HiddenBlockerOverhang)
        );
        assert!(
            report
                .alerts
                .iter()
                .any(|a| a.kind == CorneringAlertKind::ApexZeroWarrantPremiumPipe)
        );
        assert!(
            report
                .alerts
                .iter()
                .any(|a| a.kind == CorneringAlertKind::Non10b51ExecutiveOpenMarketBuy)
        );
        assert!(
            report
                .alerts
                .iter()
                .any(|a| a.kind == CorneringAlertKind::CicRetention8kSignal)
        );
    }

    #[test]
    fn toxic_financing_without_apex_funds_scores_dilutive_overhang() {
        let input = CapTableForensicsInput {
            ticker: "DILU".into(),
            basic_shares_outstanding: dec!(20_000_000),
            holdings: vec![],
            financings: vec![FinancingEventInput {
                filing_date: d(2026, 3, 1),
                form_type: "424B5".into(),
                offering_price: dec!(1.50),
                prior_close_price: dec!(2.20),
                gross_proceeds_usd: Some(dec!(12_000_000)),
                warrant_coverage_pct: dec!(100),
                pre_funded_warrant_only: false,
                participating_funds: vec!["Retail Syndicate".into()],
                accession_number: None,
            }],
            insider_buys: vec![],
            cic_8k_events: vec![],
        };

        let report = evaluate_captable_cornering(&input);
        assert_eq!(report.cornering_score, Decimal::ZERO);
        assert_eq!(report.tier, CorneringTier::DilutiveOverhang);
        assert_eq!(report.score_components.financing_score_delta, dec!(-20));
        assert!(
            report
                .alerts
                .iter()
                .any(|a| a.kind == CorneringAlertKind::ToxicWarrantOverhang)
        );
    }

    #[test]
    fn duplicate_apex_fund_entities_do_not_double_count_cluster_and_edge_cases() {
        let input = CapTableForensicsInput {
            ticker: "EDGE".into(),
            basic_shares_outstanding: dec!(100_000_000),
            holdings: vec![
                SpecialistHoldingInput {
                    fund_name: "Baker Bros. Advisors LP".into(),
                    cik: Some("0001263508".into()),
                    reported_form: "SC 13G".into(),
                    filing_date: Some(d(2026, 2, 14)),
                    common_shares: dec!(5_000_000),
                    pre_funded_warrant_shares: Decimal::ZERO,
                    convertible_preferred_shares: Decimal::ZERO,
                    standard_warrant_shares: Decimal::ZERO,
                    blocker_cap: None,
                    reported_beneficial_pct: Some(dec!(5.00)),
                },
                SpecialistHoldingInput {
                    fund_name: "667, L.P.".into(),
                    cik: None,
                    reported_form: "SC 13G".into(),
                    filing_date: Some(d(2026, 2, 14)),
                    common_shares: dec!(3_000_000),
                    pre_funded_warrant_shares: Decimal::ZERO,
                    convertible_preferred_shares: Decimal::ZERO,
                    standard_warrant_shares: Decimal::ZERO,
                    blocker_cap: None,
                    reported_beneficial_pct: Some(dec!(3.00)),
                },
            ],
            financings: vec![],
            insider_buys: vec![
                // Non-open-market grant must be ignored
                InsiderBuyInput {
                    filing_date: d(2026, 3, 1),
                    insider_name: "Dr. CSO".into(),
                    role: ExecutiveRole::Cso,
                    shares_purchased: dec!(50_000),
                    price_per_share: dec!(10.00),
                    total_value_usd: dec!(500_000),
                    is_10b5_1_plan: false,
                    is_open_market_purchase: false,
                    accession_number: None,
                },
                // Two scientific exec buys (8 + 8 = 16, capped at 15)
                InsiderBuyInput {
                    filing_date: d(2026, 3, 2),
                    insider_name: "Dr. CSO".into(),
                    role: ExecutiveRole::Cso,
                    shares_purchased: dec!(5_000),
                    price_per_share: dec!(10.00),
                    total_value_usd: dec!(50_000),
                    is_10b5_1_plan: false,
                    is_open_market_purchase: true,
                    accession_number: None,
                },
                InsiderBuyInput {
                    filing_date: d(2026, 3, 3),
                    insider_name: "Dr. CMO".into(),
                    role: ExecutiveRole::Cmo,
                    shares_purchased: dec!(5_000),
                    price_per_share: dec!(10.00),
                    total_value_usd: dec!(50_000),
                    is_10b5_1_plan: false,
                    is_open_market_purchase: true,
                    accession_number: None,
                },
            ],
            cic_8k_events: vec![
                // Missing Item 5.02 — ignored
                CicRetention8kInput {
                    filing_date: d(2026, 3, 4),
                    accession_number: "0001193125-26-000010".into(),
                    has_item_502: false,
                    is_cic_or_retention_agreement: true,
                    accelerated_vesting_on_cic: true,
                    covered_roles: vec![ExecutiveRole::Ceo],
                    summary: "Non-5.02".into(),
                },
                // Item 5.02 CIC without accelerated vesting -> +6 pts
                CicRetention8kInput {
                    filing_date: d(2026, 3, 5),
                    accession_number: "0001193125-26-000011".into(),
                    has_item_502: true,
                    is_cic_or_retention_agreement: true,
                    accelerated_vesting_on_cic: false,
                    covered_roles: vec![ExecutiveRole::Ceo],
                    summary: "Retention bonus".into(),
                },
            ],
        };

        let report = evaluate_captable_cornering(&input);
        assert_eq!(report.apex_fund_count, 1);
        assert_eq!(report.tier1_apex_count, 1);
        assert_eq!(report.total_true_economic_apex_pct, dec!(8.00));
        assert_eq!(report.qualifying_executive_buys.len(), 2);
        assert_eq!(report.score_components.executive_buy_bonus, dec!(15));
        assert_eq!(report.score_components.cic_8k_bonus, dec!(6));

        // Zero basic shares edge case never panics or divides by zero.
        let zero_res = compute_true_economic_ownership(&input.holdings[0], Decimal::ZERO);
        assert_eq!(zero_res.true_economic_ownership_pct, Decimal::ZERO);
    }
}
