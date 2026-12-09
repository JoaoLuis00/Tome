//! Phase 8A pure engine: Reverse-Implied MoA Valuation, Financing-Trap Detection,
//! and Fractional-Kelly / Binary-Loss-Cap Position Sizing (Feature #3).
//!
//! Zero I/O; exact `Decimal` math throughout.

use std::collections::HashMap;

use chrono::NaiveDate;
use rust_decimal::{Decimal, dec};

use crate::domain::catalyst_valuation::{
    BinaryRiskSettings, CatalystPayoffProfile, FinancingTrapFlag, ImpliedMoaValuation,
    MispricingSignal, SETTING_FRACTIONAL_KELLY, SETTING_MAX_BINARY_LOSS_PCT,
    SETTING_POST_MISS_CASH_HAIRCUT_PCT,
};
use crate::domain::clinical_evidence::PosCalibration;
use crate::domain::research::{
    Catalyst, CatalystOutcome, DrugProgram, FilingCategory, ProgramStage, RunwayStatus,
    RunwaySummary, SecFiling, TrialAmendmentKind, TrialRevision,
};
use crate::engine::clinical_evidence::{historical_pos_base_rate, infer_therapeutic_area};
use crate::ids::DrugProgramId;

const DEFAULT_OWNERSHIP_PCT: Decimal = dec!(100);
const DEFAULT_PEAK_SALES_MULTIPLE: Decimal = dec!(3.5);
const DAYS_PER_MONTH: Decimal = dec!(30.4375);

/// Resolve persisted `app_settings` key-value pairs into bounded [`BinaryRiskSettings`].
pub fn parse_binary_risk_settings(settings: &HashMap<String, String>) -> BinaryRiskSettings {
    let mut out = BinaryRiskSettings::default();
    if let Some(raw) = settings.get(SETTING_POST_MISS_CASH_HAIRCUT_PCT)
        && let Ok(val) = raw.trim().parse::<Decimal>()
        && (Decimal::ZERO..=dec!(100)).contains(&val)
    {
        out.post_miss_cash_haircut_pct = val.round_dp(1);
    }
    if let Some(raw) = settings.get(SETTING_FRACTIONAL_KELLY)
        && let Ok(val) = raw.trim().parse::<Decimal>()
        && val > Decimal::ZERO
        && val <= Decimal::ONE
    {
        out.fractional_kelly = val.round_dp(2);
    }
    if let Some(raw) = settings.get(SETTING_MAX_BINARY_LOSS_PCT)
        && let Ok(val) = raw.trim().parse::<Decimal>()
        && val > Decimal::ZERO
        && val <= dec!(25)
    {
        out.max_binary_loss_pct = val.round_dp(2);
    }
    out
}

/// Validate user-supplied [`BinaryRiskSettings`] before persistence.
pub fn validate_binary_risk_settings(settings: &BinaryRiskSettings) -> Result<(), String> {
    if !(Decimal::ZERO..=dec!(100)).contains(&settings.post_miss_cash_haircut_pct) {
        return Err("post_miss_cash_haircut_pct must be between 0 and 100".into());
    }
    if settings.fractional_kelly <= Decimal::ZERO || settings.fractional_kelly > Decimal::ONE {
        return Err("fractional_kelly must be in (0, 1]".into());
    }
    if settings.max_binary_loss_pct <= Decimal::ZERO || settings.max_binary_loss_pct > dec!(25) {
        return Err("max_binary_loss_pct must be in (0, 25]".into());
    }
    Ok(())
}

/// Sum positive primary-completion slippage days across tracked trial revisions.
pub fn compute_cumulative_slippage_days(revisions: &[TrialRevision]) -> i64 {
    let mut total = 0i64;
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
                total = total.saturating_add(delta);
            }
        }
    }
    total
}

fn select_lead_program(programs: &[DrugProgram]) -> Option<&DrugProgram> {
    programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued && p.is_lead)
        .max_by_key(|p| p.stage.rank())
        .or_else(|| {
            programs
                .iter()
                .filter(|p| p.stage != ProgramStage::Discontinued)
                .max_by_key(|p| p.stage.rank())
        })
}

fn program_value_denom(program: &DrugProgram) -> Option<Decimal> {
    let peak = program.peak_sales_usd?;
    if peak <= Decimal::ZERO {
        return None;
    }
    let ownership = program.ownership_pct.unwrap_or(DEFAULT_OWNERSHIP_PCT);
    let multiple = program
        .peak_sales_multiple
        .unwrap_or(DEFAULT_PEAK_SALES_MULTIPLE);
    if ownership <= Decimal::ZERO || multiple <= Decimal::ZERO {
        return None;
    }
    peak.checked_mul(ownership)?
        .checked_div(dec!(100))?
        .checked_mul(multiple)
}

fn program_estimated_value(
    program: &DrugProgram,
    calibrations: &HashMap<DrugProgramId, PosCalibration>,
) -> Option<Decimal> {
    let denom = program_value_denom(program)?;
    let pos = calibrations
        .get(&program.id)
        .map(|c| c.evidence_pos_pct)
        .or(program.probability_of_success)?;
    if !(Decimal::ZERO..=dec!(100)).contains(&pos) {
        return None;
    }
    denom.checked_mul(pos)?.checked_div(dec!(100))
}

fn next_stage_after(stage: ProgramStage) -> ProgramStage {
    match stage {
        ProgramStage::Preclinical => ProgramStage::Phase1,
        ProgramStage::Phase1 => ProgramStage::Phase2,
        ProgramStage::Phase1_2 => ProgramStage::Phase2,
        ProgramStage::Phase2 => ProgramStage::Phase3,
        ProgramStage::Phase2_3 => ProgramStage::Filed,
        ProgramStage::Phase3 => ProgramStage::Approved,
        ProgramStage::Filed => ProgramStage::Approved,
        ProgramStage::Approved => ProgramStage::Approved,
        ProgramStage::Discontinued => ProgramStage::Discontinued,
    }
}

fn hit_step_up_pos(program: &DrugProgram, current_pos: Decimal) -> Decimal {
    let ta = program
        .therapeutic_area
        .unwrap_or_else(|| infer_therapeutic_area(&program.indication));
    let next_stage = next_stage_after(program.stage);
    let next_base = historical_pos_base_rate(ta, next_stage);
    match program.stage {
        ProgramStage::Phase3 | ProgramStage::Filed | ProgramStage::Approved => dec!(100),
        _ => next_base
            .max((current_pos + dec!(25)).min(dec!(90)))
            .min(dec!(95)),
    }
}

fn months_between_with_slippage(
    today: NaiveDate,
    target_date: NaiveDate,
    slippage_days: i64,
) -> Decimal {
    let raw_days = (target_date - today).num_days().max(0);
    let total_days = raw_days.saturating_add(slippage_days.max(0));
    (Decimal::from(total_days) / DAYS_PER_MONTH).round_dp(2)
}

/// Invert live Enterprise Value against active pipeline peak sales to derive
/// Bear (0.70× peak) / Base (1.00×) / Bull (1.30×) market-implied PoS, dual
/// implied peak sales, pre-catalyst burn, and multi-asset attribution ambiguity.
#[allow(clippy::too_many_arguments)]
pub fn solve_implied_moa_valuation(
    enterprise_value_usd: Option<Decimal>,
    runway: Option<&RunwaySummary>,
    programs: &[DrugProgram],
    calibrations: &HashMap<DrugProgramId, PosCalibration>,
    catalysts: &[Catalyst],
    revisions: &[TrialRevision],
    today: NaiveDate,
    _settings: &BinaryRiskSettings,
) -> ImpliedMoaValuation {
    let slippage_days_applied = compute_cumulative_slippage_days(revisions);
    let slippage_months = Decimal::from(slippage_days_applied.max(0)) / DAYS_PER_MONTH;

    let effective_runway_months = runway.and_then(|r| {
        r.runway_months
            .map(|m| (m - slippage_months).max(Decimal::ZERO).round_dp(1))
    });

    let lead = select_lead_program(programs);

    // Find earliest upcoming catalyst on lead program (fallback: earliest upcoming on asset).
    let next_cat = lead
        .and_then(|lp| {
            catalysts
                .iter()
                .filter(|c| c.outcome == CatalystOutcome::Upcoming && c.program_id == Some(lp.id))
                .min_by_key(|c| c.target_date)
        })
        .or_else(|| {
            catalysts
                .iter()
                .filter(|c| c.outcome == CatalystOutcome::Upcoming)
                .min_by_key(|c| c.target_date)
        });

    let projected_pre_catalyst_burn_usd = match (runway, next_cat) {
        (Some(r), Some(cat)) if r.status == RunwayStatus::Burning => {
            r.monthly_burn.filter(|b| *b > Decimal::ZERO).map(|mb| {
                let months =
                    months_between_with_slippage(today, cat.target_date, slippage_days_applied);
                (mb * months).round_dp(2)
            })
        }
        _ => None,
    };

    // Multi-asset rNPV attribution share.
    let mut total_active_rnpv = Decimal::ZERO;
    let mut valued_active_count = 0usize;
    let mut lead_rnpv = Decimal::ZERO;
    let mut non_lead_rnpv = Decimal::ZERO;

    for p in programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
    {
        if let Some(val) = program_estimated_value(p, calibrations) {
            valued_active_count += 1;
            total_active_rnpv += val;
            if lead.is_some_and(|lp| lp.id == p.id) {
                lead_rnpv = val;
            } else {
                non_lead_rnpv += val;
            }
        }
    }

    let lead_rnpv_share_pct = if total_active_rnpv > Decimal::ZERO && lead_rnpv > Decimal::ZERO {
        Some((lead_rnpv * dec!(100) / total_active_rnpv).round_dp(1))
    } else {
        None
    };
    let multi_asset_ambiguity =
        valued_active_count >= 2 && lead_rnpv_share_pct.is_some_and(|share| share < dec!(65));

    let evidence_pos_pct = lead.and_then(|lp| {
        calibrations
            .get(&lp.id)
            .map(|c| c.evidence_pos_pct)
            .or(lp.probability_of_success)
    });

    let Some(lead_prog) = lead else {
        return ImpliedMoaValuation {
            bear_implied_pos_pct: None,
            base_implied_pos_pct: None,
            bull_implied_pos_pct: None,
            implied_peak_sales_usd: None,
            evidence_pos_pct: None,
            pos_edge_pp: None,
            lead_rnpv_share_pct,
            multi_asset_ambiguity,
            projected_pre_catalyst_burn_usd,
            effective_runway_months,
            slippage_days_applied,
        };
    };

    let (bear_implied_pos_pct, base_implied_pos_pct, bull_implied_pos_pct, implied_peak_sales_usd) =
        match (enterprise_value_usd, program_value_denom(lead_prog)) {
            (Some(ev), Some(denom)) if denom > Decimal::ZERO => {
                // Lead EV attributed after stripping non-lead active pipeline value.
                let ev_for_lead = (ev - non_lead_rnpv).max(Decimal::ZERO);
                let solve_pos = |scale: Decimal| -> Option<Decimal> {
                    let scaled_denom = denom.checked_mul(scale)?;
                    if scaled_denom <= Decimal::ZERO {
                        return None;
                    }
                    let raw = (ev_for_lead * dec!(100)) / scaled_denom;
                    Some(raw.clamp(Decimal::ZERO, dec!(100)).round_dp(1))
                };
                // Bear peak sales (0.70x) requires higher PoS to justify EV;
                // Bull peak sales (1.30x) requires lower PoS to justify EV.
                let bear = solve_pos(dec!(0.70));
                let base = solve_pos(Decimal::ONE);
                let bull = solve_pos(dec!(1.30));

                let implied_peak =
                    evidence_pos_pct
                        .filter(|p| *p > Decimal::ZERO)
                        .and_then(|pos| {
                            let own = lead_prog.ownership_pct.unwrap_or(DEFAULT_OWNERSHIP_PCT);
                            let mult = lead_prog
                                .peak_sales_multiple
                                .unwrap_or(DEFAULT_PEAK_SALES_MULTIPLE);
                            let factor = (pos / dec!(100)) * (own / dec!(100)) * mult;
                            if factor > Decimal::ZERO {
                                Some((ev_for_lead / factor).round_dp(2))
                            } else {
                                None
                            }
                        });
                (bear, base, bull, implied_peak)
            }
            _ => (None, None, None, None),
        };

    let pos_edge_pp = match (evidence_pos_pct, base_implied_pos_pct) {
        (Some(ev_pos), Some(imp)) => Some((ev_pos - imp).round_dp(1)),
        _ => None,
    };

    ImpliedMoaValuation {
        bear_implied_pos_pct,
        base_implied_pos_pct,
        bull_implied_pos_pct,
        implied_peak_sales_usd,
        evidence_pos_pct,
        pos_edge_pp,
        lead_rnpv_share_pct,
        multi_asset_ambiguity,
        projected_pre_catalyst_burn_usd,
        effective_runway_months,
        slippage_days_applied,
    }
}

/// Evaluate financing traps for a specific upcoming catalyst against cash runway,
/// projected pre-catalyst burn, slippage history, and recent dilution filings.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_catalyst_financing_flags(
    catalyst: &Catalyst,
    enterprise_value_usd: Option<Decimal>,
    runway: Option<&RunwaySummary>,
    filings: &[SecFiling],
    slippage_days: i64,
    multi_asset_ambiguity: bool,
    today: NaiveDate,
) -> Vec<FinancingTrapFlag> {
    let mut flags = Vec::new();
    let months_to_cat = months_between_with_slippage(today, catalyst.target_date, slippage_days);

    if let Some(r) = runway
        && r.status == RunwayStatus::Burning
    {
        let buffer_required = if slippage_days > 0 { dec!(9) } else { dec!(6) };
        let recent_shelf = filings.iter().any(|f| {
            f.category == FilingCategory::Dilution && (today - f.filing_date).num_days() <= 180
        });

        let cliff_by_runway = r
            .runway_months
            .is_some_and(|rm| rm < months_to_cat + buffer_required);
        let cliff_by_shelf = recent_shelf && r.runway_months.is_some_and(|rm| rm < dec!(12));

        if cliff_by_runway || cliff_by_shelf {
            flags.push(FinancingTrapFlag::PreCatalystDilutionCliff);
        }

        if let (Some(ev), Some(net_cash), Some(mb)) =
            (enterprise_value_usd, r.net_cash, r.monthly_burn)
            && ev <= Decimal::ZERO
            && net_cash > Decimal::ZERO
            && mb > Decimal::ZERO
        {
            let projected_burn = mb * months_to_cat;
            if projected_burn > net_cash * dec!(0.40) {
                flags.push(FinancingTrapFlag::FakeBelowCashMirage);
            }
        }
    }

    if multi_asset_ambiguity {
        flags.push(FinancingTrapFlag::MultiAssetAttributionAmbiguity);
    }

    flags
}

/// Compute asymmetric Hit / Miss payoff, expected value, up/down skew, raw Kelly,
/// and conservative loss-capped max position weight for a single upcoming catalyst.
#[allow(clippy::too_many_arguments)]
pub fn compute_catalyst_payoff(
    catalyst: &Catalyst,
    programs: &[DrugProgram],
    calibrations: &HashMap<DrugProgramId, PosCalibration>,
    market_cap_usd: Option<Decimal>,
    enterprise_value_usd: Option<Decimal>,
    runway: Option<&RunwaySummary>,
    filings: &[SecFiling],
    revisions: &[TrialRevision],
    today: NaiveDate,
    settings: &BinaryRiskSettings,
) -> CatalystPayoffProfile {
    let slippage_days = compute_cumulative_slippage_days(revisions);
    let target_program = catalyst
        .program_id
        .and_then(|pid| programs.iter().find(|p| p.id == pid))
        .or_else(|| select_lead_program(programs));

    // Compute multi-asset ambiguity & residual non-target pipeline value.
    let mut total_active_rnpv = Decimal::ZERO;
    let mut valued_count = 0usize;
    let mut target_rnpv = Decimal::ZERO;
    let mut non_target_rnpv = Decimal::ZERO;
    for p in programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
    {
        if let Some(val) = program_estimated_value(p, calibrations) {
            valued_count += 1;
            total_active_rnpv += val;
            if target_program.is_some_and(|tp| tp.id == p.id) {
                target_rnpv = val;
            } else {
                non_target_rnpv += val;
            }
        }
    }
    let multi_asset_ambiguity = valued_count >= 2
        && total_active_rnpv > Decimal::ZERO
        && (target_rnpv * dec!(100) / total_active_rnpv) < dec!(65);

    let financing_flags = evaluate_catalyst_financing_flags(
        catalyst,
        enterprise_value_usd,
        runway,
        filings,
        slippage_days,
        multi_asset_ambiguity,
        today,
    );
    let dilution_adjusted = financing_flags.contains(&FinancingTrapFlag::PreCatalystDilutionCliff);

    let Some(prog) = target_program else {
        return CatalystPayoffProfile {
            catalyst_id: catalyst.id,
            program_id: catalyst.program_id,
            program_name: None,
            hit_ev_usd: None,
            miss_floor_ev_usd: None,
            hit_upside_pct: None,
            miss_downside_pct: None,
            expected_value_pct: None,
            up_down_skew: None,
            raw_kelly_pct: None,
            recommended_max_weight_pct: None,
            dilution_adjusted,
            financing_flags,
        };
    };

    let cal = calibrations.get(&prog.id);
    let pos_pct = cal
        .map(|c| c.evidence_pos_pct)
        .or(prog.probability_of_success);
    let low_confidence = cal.is_some_and(|c| c.confidence.eq_ignore_ascii_case("low"));

    let (Some(denom), Some(pos), Some(mcap)) = (
        program_value_denom(prog),
        pos_pct,
        market_cap_usd.filter(|m| *m > Decimal::ZERO),
    ) else {
        return CatalystPayoffProfile {
            catalyst_id: catalyst.id,
            program_id: Some(prog.id),
            program_name: Some(prog.name.clone()),
            hit_ev_usd: None,
            miss_floor_ev_usd: None,
            hit_upside_pct: None,
            miss_downside_pct: None,
            expected_value_pct: None,
            up_down_skew: None,
            raw_kelly_pct: None,
            recommended_max_weight_pct: None,
            dilution_adjusted,
            financing_flags,
        };
    };

    let months_to_cat = months_between_with_slippage(today, catalyst.target_date, slippage_days);
    let pre_cat_burn = runway
        .filter(|r| r.status == RunwayStatus::Burning)
        .and_then(|r| r.monthly_burn)
        .filter(|b| *b > Decimal::ZERO)
        .map(|mb| mb * months_to_cat)
        .unwrap_or(Decimal::ZERO);
    let current_net_cash = runway.and_then(|r| r.net_cash).unwrap_or(Decimal::ZERO);
    let residual_net_cash = (current_net_cash - pre_cat_burn).max(Decimal::ZERO);
    let haircut_factor = settings.post_miss_cash_haircut_pct / dec!(100);
    let miss_cash_floor = (residual_net_cash * haircut_factor).round_dp(2);

    // Hit scenario: lead program steps up to next-stage PoS; residual cash remains intact.
    let hit_pos = hit_step_up_pos(prog, pos);
    let hit_prog_val = (denom * hit_pos / dec!(100)).round_dp(2);
    let hit_ev_usd = (hit_prog_val + non_target_rnpv).round_dp(2);
    let hit_equity_raw = hit_ev_usd + residual_net_cash;
    // Dock Hit equity by 20% when PreCatalystDilutionCliff is flagged.
    let hit_equity = if dilution_adjusted {
        (hit_equity_raw * dec!(0.80)).round_dp(2)
    } else {
        hit_equity_raw
    };

    // Miss scenario: failed program goes to zero; market values company at hair-cut residual cash + non-target pipeline.
    let miss_floor_equity = (miss_cash_floor + non_target_rnpv).round_dp(2);
    let miss_floor_ev_usd = non_target_rnpv.round_dp(2);

    let hit_upside_pct = (((hit_equity - mcap) * dec!(100)) / mcap).round_dp(1);
    let miss_downside_pct = (((mcap - miss_floor_equity) * dec!(100)) / mcap)
        .clamp(Decimal::ZERO, dec!(99))
        .round_dp(1);

    let p = (pos / dec!(100)).clamp(Decimal::ZERO, Decimal::ONE);
    let q = Decimal::ONE - p;
    let expected_value_pct = (p * hit_upside_pct - q * miss_downside_pct).round_dp(1);

    let up_down_skew = if miss_downside_pct > Decimal::ZERO {
        Some((hit_upside_pct / miss_downside_pct).round_dp(2))
    } else if hit_upside_pct > Decimal::ZERO {
        Some(dec!(99.99))
    } else {
        None
    };

    let (raw_kelly_pct, recommended_max_weight_pct) =
        if hit_upside_pct > Decimal::ZERO && miss_downside_pct > Decimal::ZERO {
            let b = hit_upside_pct / dec!(100);
            let l = miss_downside_pct / dec!(100);
            let raw_f = (p / l) - (q / b);
            let raw_kelly = (raw_f * dec!(100)).max(Decimal::ZERO).round_dp(2);
            let mut frac_kelly = raw_kelly * settings.fractional_kelly;
            if low_confidence {
                frac_kelly *= dec!(0.75);
            }
            let loss_cap_wt = (settings.max_binary_loss_pct * dec!(100) / miss_downside_pct)
                .min(dec!(25))
                .max(Decimal::ZERO);
            let rec = frac_kelly.min(loss_cap_wt).max(Decimal::ZERO).round_dp(2);
            (Some(raw_kelly), Some(rec))
        } else if hit_upside_pct > Decimal::ZERO && miss_downside_pct == Decimal::ZERO {
            // Free option (residual cash floor >= market cap): cap at single-name
            // fractional-Kelly ceiling rather than collapsing to 0%.
            let raw_kelly = dec!(100);
            let mut rec = (raw_kelly * settings.fractional_kelly).min(dec!(25));
            if low_confidence {
                rec *= dec!(0.75);
            }
            if dilution_adjusted {
                rec *= dec!(0.75);
            }
            (Some(raw_kelly), Some(rec.max(Decimal::ZERO).round_dp(2)))
        } else {
            (Some(Decimal::ZERO), Some(Decimal::ZERO))
        };

    CatalystPayoffProfile {
        catalyst_id: catalyst.id,
        program_id: Some(prog.id),
        program_name: Some(prog.name.clone()),
        hit_ev_usd: Some(hit_ev_usd),
        miss_floor_ev_usd: Some(miss_floor_ev_usd),
        hit_upside_pct: Some(hit_upside_pct),
        miss_downside_pct: Some(miss_downside_pct),
        expected_value_pct: Some(expected_value_pct),
        up_down_skew,
        raw_kelly_pct,
        recommended_max_weight_pct,
        dilution_adjusted,
        financing_flags,
    }
}

/// Detect actionable mispricing signals combining reverse-implied PoS, financing traps,
/// and 13F specialist fund accumulation (with filing-age guard).
pub fn detect_mispricing_signals(
    enterprise_value_usd: Option<Decimal>,
    implied: &ImpliedMoaValuation,
    financing_flags: &[FinancingTrapFlag],
    tracked_funds_added_count: usize,
    smart_money_filing_age_days: Option<i64>,
) -> Vec<MispricingSignal> {
    let mut signals = Vec::new();
    let has_cash_trap = financing_flags.contains(&FinancingTrapFlag::FakeBelowCashMirage)
        || financing_flags.contains(&FinancingTrapFlag::PreCatalystDilutionCliff);

    let free_option_price = enterprise_value_usd.is_some_and(|ev| ev <= Decimal::ZERO)
        || implied
            .base_implied_pos_pct
            .is_some_and(|imp| imp <= dec!(10));
    let credible_evidence = implied
        .evidence_pos_pct
        .is_some_and(|ev_pos| ev_pos >= dec!(20));

    if free_option_price && credible_evidence && !has_cash_trap {
        signals.push(MispricingSignal::FreeOptionMoa);
    }

    let fresh_13f = smart_money_filing_age_days.is_none_or(|age| age <= 135);
    if implied.pos_edge_pp.is_some_and(|edge| edge >= dec!(10))
        && tracked_funds_added_count >= 2
        && fresh_13f
    {
        signals.push(MispricingSignal::SilentSmartMoneyAccumulation);
    }

    signals
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::clinical_evidence::TherapeuticArea;
    use crate::domain::research::{
        CatalystImpact, CatalystType, DatePrecision, DrugModality, RunwayTier, TrialAmendment,
        TrialAmendmentSeverity,
    };
    use crate::ids::{AssetId, CatalystId, ClinicalTrialId, TrialRevisionId};
    use chrono::Utc;

    fn sample_program(asset_id: AssetId, peak_m: i64, pos: Decimal, is_lead: bool) -> DrugProgram {
        let now = Utc::now();
        DrugProgram {
            id: DrugProgramId::new(),
            asset_id,
            name: if is_lead {
                "VK2735".into()
            } else {
                "VK2809".into()
            },
            modality: DrugModality::Peptide,
            mechanism_of_action: "GLP-1/GIP agonist".into(),
            indication: "Obesity".into(),
            therapeutic_area: Some(TherapeuticArea::Cardiometabolic),
            stage: ProgramStage::Phase2,
            is_lead,
            partner_name: None,
            peak_sales_usd: Some(Decimal::from(peak_m) * dec!(1_000_000)),
            probability_of_success: Some(pos),
            ownership_pct: Some(dec!(100)),
            peak_sales_multiple: Some(dec!(4)),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            position: 0,
            created_at: now,
            updated_at: now,
        }
    }

    fn sample_runway(net_cash_m: i64, monthly_burn_m: i64, runway_mo: Decimal) -> RunwaySummary {
        RunwaySummary {
            reporting_currency: "USD".into(),
            total_cash: Some(Decimal::from(net_cash_m) * dec!(1_000_000)),
            cash_is_override: false,
            total_debt: Some(Decimal::ZERO),
            debt_is_override: false,
            net_cash: Some(Decimal::from(net_cash_m) * dec!(1_000_000)),
            effective_quarterly_burn: Some(Decimal::from(monthly_burn_m * 3) * dec!(1_000_000)),
            burn_is_override: false,
            monthly_burn: Some(Decimal::from(monthly_burn_m) * dec!(1_000_000)),
            runway_months: Some(runway_mo),
            reported_runway_months: Some(runway_mo),
            anchor_date: None,
            elapsed_months: None,
            cash_out_date: None,
            status: RunwayStatus::Burning,
            tier: RunwayTier::Healthy,
            dilution_1y_pct: None,
            dilution_3y_pct: None,
            rd_expense_ttm: None,
            shares_outstanding: None,
            period_end_date: None,
        }
    }

    fn sample_catalyst(asset_id: AssetId, prog_id: DrugProgramId, date: NaiveDate) -> Catalyst {
        let now = Utc::now();
        Catalyst {
            id: CatalystId::new(),
            asset_id,
            program_id: Some(prog_id),
            trial_id: None,
            title: "Phase 2b readout".into(),
            catalyst_type: CatalystType::Phase2Readout,
            date_precision: DatePrecision::Quarter,
            target_date: date,
            date_label: "Q4 2026".into(),
            impact: CatalystImpact::Binary,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn implied_pos_solves_bear_base_bull_and_edge() {
        let asset_id = AssetId::new();
        // Peak = $1B, 100% own, 4x multiple => denom = $4B. EV = $1B => base implied PoS = 25.0%.
        let prog = sample_program(asset_id, 1000, dec!(40), true);
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let cat = sample_catalyst(
            asset_id,
            prog.id,
            NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
        );
        let runway = sample_runway(500, 20, dec!(25));
        let settings = BinaryRiskSettings::default();

        let val = solve_implied_moa_valuation(
            Some(dec!(1_000_000_000)),
            Some(&runway),
            &[prog],
            &HashMap::new(),
            &[cat],
            &[],
            today,
            &settings,
        );

        assert_eq!(val.base_implied_pos_pct, Some(dec!(25.0)));
        assert_eq!(val.bear_implied_pos_pct, Some(dec!(35.7)));
        assert_eq!(val.bull_implied_pos_pct, Some(dec!(19.2)));
        assert_eq!(val.pos_edge_pp, Some(dec!(15.0)));
        assert!(!val.multi_asset_ambiguity);
    }

    #[test]
    fn negative_ev_below_cash_detects_free_option_vs_mirage() {
        let asset_id = AssetId::new();
        let prog = sample_program(asset_id, 500, dec!(35), true);
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let cat = sample_catalyst(
            asset_id,
            prog.id,
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        );
        let settings = BinaryRiskSettings::default();

        // Healthy cash ($300M), low burn ($5M/mo -> $55M pre-cat burn = 18% of cash): FreeOptionMoa
        let healthy = sample_runway(300, 5, dec!(60));
        let implied = solve_implied_moa_valuation(
            Some(dec!(-50_000_000)),
            Some(&healthy),
            std::slice::from_ref(&prog),
            &HashMap::new(),
            std::slice::from_ref(&cat),
            &[],
            today,
            &settings,
        );
        assert_eq!(implied.base_implied_pos_pct, Some(dec!(0.0)));
        let flags_healthy = evaluate_catalyst_financing_flags(
            &cat,
            Some(dec!(-50_000_000)),
            Some(&healthy),
            &[],
            0,
            false,
            today,
        );
        assert!(flags_healthy.is_empty());
        let sigs = detect_mispricing_signals(
            Some(dec!(-50_000_000)),
            &implied,
            &flags_healthy,
            2,
            Some(45),
        );
        assert!(sigs.contains(&MispricingSignal::FreeOptionMoa));
        assert!(sigs.contains(&MispricingSignal::SilentSmartMoneyAccumulation));

        // High burn ($15M/mo -> $165M pre-cat burn > 40% of $250M cash): FakeBelowCashMirage blocks FreeOptionMoa
        let mirage = sample_runway(250, 15, dec!(16.7));
        let flags_mirage = evaluate_catalyst_financing_flags(
            &cat,
            Some(dec!(-50_000_000)),
            Some(&mirage),
            &[],
            0,
            false,
            today,
        );
        assert!(flags_mirage.contains(&FinancingTrapFlag::FakeBelowCashMirage));
        assert!(flags_mirage.contains(&FinancingTrapFlag::PreCatalystDilutionCliff));
        let sigs_mirage =
            detect_mispricing_signals(Some(dec!(-50_000_000)), &implied, &flags_mirage, 0, None);
        assert!(!sigs_mirage.contains(&MispricingSignal::FreeOptionMoa));
    }

    #[test]
    fn catalyst_payoff_applies_haircut_and_kelly_loss_cap() {
        let asset_id = AssetId::new();
        let prog = sample_program(asset_id, 1000, dec!(45), true);
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let cat = sample_catalyst(
            asset_id,
            prog.id,
            NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
        );
        let runway = sample_runway(200, 5, dec!(40));
        let settings = BinaryRiskSettings::default(); // 65% haircut, 0.25 Kelly, 3.0% loss cap

        let payoff = compute_catalyst_payoff(
            &cat,
            &[prog],
            &HashMap::new(),
            Some(dec!(1_000_000_000)),
            Some(dec!(800_000_000)),
            Some(&runway),
            &[],
            &[],
            today,
            &settings,
        );

        assert!(payoff.hit_upside_pct.unwrap() > dec!(100));
        // Miss floor = 0.65 * (~175M residual cash) ~= $114M -> ~88.6% downside -> 3% / 88.6% = ~3.39% max weight
        assert!(payoff.miss_downside_pct.unwrap() > dec!(85));
        let rec = payoff.recommended_max_weight_pct.unwrap();
        assert!(rec > Decimal::ZERO && rec <= dec!(3.6));
        assert!(!payoff.dilution_adjusted);
    }

    #[test]
    fn cumulative_slippage_days_only_counts_positive_pushes() {
        let rev = TrialRevision {
            id: TrialRevisionId::new(),
            trial_id: ClinicalTrialId::new(),
            nct_id: "NCT01234567".into(),
            detected_at: Utc::now(),
            summary: "pushed".into(),
            amendments: vec![
                TrialAmendment {
                    kind: TrialAmendmentKind::PrimaryCompletionChanged,
                    field: "primary_completion_date".into(),
                    old_value: Some("2026-06-01".into()),
                    new_value: Some("2026-09-01".into()),
                    severity: TrialAmendmentSeverity::Warning,
                    summary: "push".into(),
                },
                TrialAmendment {
                    kind: TrialAmendmentKind::PrimaryCompletionChanged,
                    field: "primary_completion_date".into(),
                    old_value: Some("2026-09-01".into()),
                    new_value: Some("2026-08-01".into()),
                    severity: TrialAmendmentSeverity::Warning,
                    summary: "pulled in".into(),
                },
            ],
        };
        assert_eq!(compute_cumulative_slippage_days(&[rev]), 92);
    }

    #[test]
    fn free_option_zero_downside_uses_fractional_kelly_ceiling_and_dilution_discount() {
        let asset_id = AssetId::new();
        let prog = sample_program(asset_id, 1000, dec!(45), true);
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let cat = sample_catalyst(
            asset_id,
            prog.id,
            NaiveDate::from_ymd_opt(2026, 5, 1).unwrap(),
        );
        let settings = BinaryRiskSettings::default(); // 65% haircut, 0.25 Kelly, 3.0% loss cap

        // Net cash = $500M, burn = $2M/mo -> ~$492M residual cash -> 65% floor = ~$320M >= $300M mcap -> miss_downside = 0%
        let healthy = sample_runway(500, 2, dec!(250));
        let payoff = compute_catalyst_payoff(
            &cat,
            std::slice::from_ref(&prog),
            &HashMap::new(),
            Some(dec!(300_000_000)),
            Some(dec!(-200_000_000)),
            Some(&healthy),
            &[],
            &[],
            today,
            &settings,
        );
        assert_eq!(payoff.miss_downside_pct, Some(dec!(0.0)));
        assert_eq!(payoff.up_down_skew, Some(dec!(99.99)));
        assert_eq!(payoff.raw_kelly_pct, Some(dec!(100)));
        assert_eq!(payoff.recommended_max_weight_pct, Some(dec!(25.00)));
        assert!(!payoff.dilution_adjusted);

        // With dilution cliff (runway 8m < 4m + 6m buffer) -> 0.75x dilution discount => 18.75%
        let tight = sample_runway(500, 62, dec!(8));
        // Still keep mcap <= 65% * (500 - ~248) = ~163M so miss_downside == 0% while PreCatalystDilutionCliff fires
        let payoff_dil = compute_catalyst_payoff(
            &cat,
            &[prog],
            &HashMap::new(),
            Some(dec!(120_000_000)),
            Some(dec!(-380_000_000)),
            Some(&tight),
            &[],
            &[],
            today,
            &settings,
        );
        assert_eq!(payoff_dil.miss_downside_pct, Some(dec!(0.0)));
        assert!(payoff_dil.dilution_adjusted);
        assert_eq!(payoff_dil.raw_kelly_pct, Some(dec!(100)));
        assert_eq!(payoff_dil.recommended_max_weight_pct, Some(dec!(18.75)));
    }
}
