//! Phase 8A pure engine: Portfolio MoA Concentration, Structural Biological Overlap,
//! Effective Independent Bets (N_eff), Biological Shock Stress Testing, and
//! Pre-Trade Overlap Guardrails (Feature #4).
//!
//! Zero I/O; exact `Decimal` math throughout.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::TherapeuticArea;
use crate::domain::moa_exposure::{
    BiologicalOverlapPair, BiologicalShockKind, BiologicalShockResult, BiologicalShockSpec,
    CatalystExposureWindows, CatalystWindowEvent, CatalystWindowSummary, MoaExposureBucket,
    PortfolioMoaExposure, ShockAffectedHolding, TradeMoaOverlapCheck,
};
use crate::domain::research::{Catalyst, CatalystOutcome, DrugModality, ProgramStage};
use crate::domain::target_biology::TargetActionType;
use crate::ids::{AssetId, DrugProgramId, PortfolioId};

/// Target link metadata attached to a program for pure exposure computation.
#[derive(Debug, Clone)]
pub struct ProgramTargetExposureInput {
    pub hgnc_symbol: String,
    pub target_name: String,
    pub action_type: TargetActionType,
    pub pathways: Vec<String>,
}

/// Active program metadata attached to a holding for pure exposure attribution.
#[derive(Debug, Clone)]
pub struct ProgramExposureInput {
    pub program_id: DrugProgramId,
    pub name: String,
    pub modality: DrugModality,
    pub therapeutic_area: TherapeuticArea,
    pub stage: ProgramStage,
    pub is_lead: bool,
    pub estimated_value_usd: Option<Decimal>,
    pub targets: Vec<ProgramTargetExposureInput>,
}

/// Held asset input for portfolio MoA exposure and shock simulation.
#[derive(Debug, Clone)]
pub struct HoldingMoaInput {
    pub asset_id: AssetId,
    pub ticker: String,
    pub market_value_usd: Decimal,
    /// Company `net_cash / market_cap` ratio (0..=1), used to scale the post-miss
    /// cash floor proportionally to the user's position value.
    pub cash_to_mcap_ratio: Option<Decimal>,
    pub programs: Vec<ProgramExposureInput>,
    pub upcoming_catalysts: Vec<Catalyst>,
}

/// Unheld rival catalyst that shares one or more targets with portfolio holdings.
#[derive(Debug, Clone)]
pub struct RivalCatalystInput {
    pub catalyst: Catalyst,
    pub asset_id: AssetId,
    pub ticker: String,
    pub shared_targets: Vec<String>,
}

/// Returns `true` when two pharmacological actions on the same target are biologically
/// opposite (e.g., Agonist vs Antagonist/Inhibitor/Degrader/GeneSilencer), so positive
/// contagion is neutralized to `0.00` structural overlap.
pub fn is_opposite_action(a: TargetActionType, b: TargetActionType) -> bool {
    let is_activating = |x: TargetActionType| matches!(x, TargetActionType::Agonist);
    let is_suppressing = |x: TargetActionType| {
        matches!(
            x,
            TargetActionType::Antagonist
                | TargetActionType::Inhibitor
                | TargetActionType::Degrader
                | TargetActionType::GeneSilencer
                | TargetActionType::Antibody
        )
    };
    (is_activating(a) && is_suppressing(b)) || (is_suppressing(a) && is_activating(b))
}

fn active_program_weights(
    programs: &[ProgramExposureInput],
) -> Vec<(&ProgramExposureInput, Decimal)> {
    let active: Vec<&ProgramExposureInput> = programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
        .collect();
    if active.is_empty() {
        return Vec::new();
    }

    let valued_sum: Decimal = active
        .iter()
        .filter_map(|p| p.estimated_value_usd.filter(|v| *v > Decimal::ZERO))
        .sum();
    if valued_sum > Decimal::ZERO {
        let mut weighted = Vec::new();
        for p in &active {
            if let Some(v) = p.estimated_value_usd.filter(|v| *v > Decimal::ZERO) {
                weighted.push((*p, v / valued_sum));
            }
        }
        return weighted;
    }

    if let Some(lead) = active
        .iter()
        .copied()
        .filter(|p| p.is_lead)
        .max_by_key(|p| p.stage.rank())
    {
        return vec![(lead, Decimal::ONE)];
    }

    let equal = Decimal::ONE / Decimal::from(active.len() as i64);
    active.into_iter().map(|p| (p, equal)).collect()
}

type HoldingSignature = (
    HashMap<String, Vec<TargetActionType>>,
    BTreeSet<String>,
    HashSet<(DrugModality, TherapeuticArea)>,
);

fn collect_holding_signatures(holding: &HoldingMoaInput) -> HoldingSignature {
    let mut targets: HashMap<String, Vec<TargetActionType>> = HashMap::new();
    let mut pathways: BTreeSet<String> = BTreeSet::new();
    let mut mod_ta: HashSet<(DrugModality, TherapeuticArea)> = HashSet::new();

    for p in holding
        .programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
    {
        mod_ta.insert((p.modality, p.therapeutic_area));
        for t in &p.targets {
            let sym = t.hgnc_symbol.trim().to_ascii_uppercase();
            if !sym.is_empty() {
                targets.entry(sym).or_default().push(t.action_type);
            }
            for pw in &t.pathways {
                let clean = pw.trim();
                if !clean.is_empty() {
                    pathways.insert(clean.to_string());
                }
            }
        }
    }
    (targets, pathways, mod_ta)
}

/// Compute pairwise **Structural Biological Overlap** (`0.00` – `0.85`) between two holdings.
/// Explicitly treats opposite `TargetActionType` pairs as `0.00` (neutralized).
pub fn compute_structural_biological_overlap(
    a: &HoldingMoaInput,
    b: &HoldingMoaInput,
) -> Option<BiologicalOverlapPair> {
    let (targets_a, pathways_a, mod_ta_a) = collect_holding_signatures(a);
    let (targets_b, pathways_b, mod_ta_b) = collect_holding_signatures(b);

    let mut shared_targets = Vec::new();
    let mut best_target_score = Decimal::ZERO;
    let mut any_non_opposite_target = false;
    let mut any_opposite_target = false;

    for (sym, acts_a) in &targets_a {
        if let Some(acts_b) = targets_b.get(sym) {
            shared_targets.push(sym.clone());
            for &aa in acts_a {
                for &ab in acts_b {
                    if is_opposite_action(aa, ab) {
                        any_opposite_target = true;
                    } else if aa == ab {
                        any_non_opposite_target = true;
                        best_target_score = best_target_score.max(dec!(0.85));
                    } else {
                        any_non_opposite_target = true;
                        best_target_score = best_target_score.max(dec!(0.50));
                    }
                }
            }
        }
    }
    shared_targets.sort();

    let shared_pathways: Vec<String> = pathways_a.intersection(&pathways_b).cloned().collect();
    let shared_mod_ta = mod_ta_a.intersection(&mod_ta_b).next().is_some();

    if !shared_targets.is_empty() && !any_non_opposite_target && any_opposite_target {
        return Some(BiologicalOverlapPair {
            asset_a_id: a.asset_id,
            ticker_a: a.ticker.clone(),
            asset_b_id: b.asset_id,
            ticker_b: b.ticker.clone(),
            overlap_score: dec!(0.00),
            reason: "Opposite MoA on shared target (neutralized)".to_string(),
            shared_targets,
            shared_pathways,
            opposite_action_neutralized: true,
        });
    }

    let (score, label) = if best_target_score >= dec!(0.85) {
        (dec!(0.85), "Shared target & action")
    } else if best_target_score >= dec!(0.50) {
        (dec!(0.50), "Shared target (different action)")
    } else if !shared_pathways.is_empty() {
        (dec!(0.30), "Shared biological pathway")
    } else if shared_mod_ta {
        (dec!(0.20), "Same modality & therapeutic area")
    } else {
        return None;
    };

    Some(BiologicalOverlapPair {
        asset_a_id: a.asset_id,
        ticker_a: a.ticker.clone(),
        asset_b_id: b.asset_id,
        ticker_b: b.ticker.clone(),
        overlap_score: score,
        reason: label.to_string(),
        shared_targets,
        shared_pathways,
        opposite_action_neutralized: false,
    })
}

fn compute_effective_bets(
    biotech_holdings: &[&HoldingMoaInput],
    biotech_nav: Decimal,
    pair_scores: &HashMap<(AssetId, AssetId), Decimal>,
) -> Decimal {
    if biotech_holdings.is_empty() || biotech_nav <= Decimal::ZERO {
        return Decimal::ZERO;
    }
    let weights: Vec<(AssetId, Decimal)> = biotech_holdings
        .iter()
        .map(|h| (h.asset_id, h.market_value_usd / biotech_nav))
        .collect();

    let mut denom = Decimal::ZERO;
    for (i, (id_i, w_i)) in weights.iter().enumerate() {
        for (j, (id_j, w_j)) in weights.iter().enumerate() {
            let r = if i == j {
                Decimal::ONE
            } else {
                pair_scores
                    .get(&(*id_i, *id_j))
                    .or_else(|| pair_scores.get(&(*id_j, *id_i)))
                    .copied()
                    .unwrap_or(Decimal::ZERO)
            };
            denom += *w_i * *w_j * r;
        }
    }

    if denom > Decimal::ZERO {
        let mut v = (Decimal::ONE / denom).round_dp(2);
        v.rescale(2);
        v
    } else {
        dec!(0.00)
    }
}

fn finalize_buckets(
    map: BTreeMap<String, (String, Decimal, BTreeSet<AssetId>, BTreeSet<String>)>,
    total_nav_usd: Decimal,
) -> Vec<MoaExposureBucket> {
    let mut buckets: Vec<MoaExposureBucket> = map
        .into_iter()
        .map(|(key, (label, nav_usd, asset_ids, tickers))| {
            let nav_pct = if total_nav_usd > Decimal::ZERO {
                (nav_usd * dec!(100) / total_nav_usd).round_dp(1)
            } else {
                Decimal::ZERO
            };
            MoaExposureBucket {
                key,
                label,
                nav_usd: nav_usd.round_dp(2),
                nav_pct,
                asset_ids: asset_ids.into_iter().collect(),
                tickers: tickers.into_iter().collect(),
            }
        })
        .collect();
    buckets.sort_by(|a, b| b.nav_usd.cmp(&a.nav_usd).then_with(|| a.key.cmp(&b.key)));
    buckets
}

fn build_catalyst_window(
    horizon_days: i64,
    today: NaiveDate,
    total_nav_usd: Decimal,
    holdings: &[HoldingMoaInput],
    rivals: &[RivalCatalystInput],
    target_to_holdings: &HashMap<String, Vec<(AssetId, Decimal)>>,
) -> CatalystWindowSummary {
    let cutoff = today + chrono::Duration::days(horizon_days);
    let mut events = Vec::new();
    let mut direct_assets: HashMap<AssetId, Decimal> = HashMap::new();
    let mut indirect_assets: HashMap<AssetId, Decimal> = HashMap::new();

    for h in holdings {
        if h.market_value_usd <= Decimal::ZERO {
            continue;
        }
        let h_pct = if total_nav_usd > Decimal::ZERO {
            (h.market_value_usd * dec!(100) / total_nav_usd).round_dp(1)
        } else {
            Decimal::ZERO
        };
        for c in &h.upcoming_catalysts {
            if c.outcome != CatalystOutcome::Upcoming
                || c.target_date < today
                || c.target_date > cutoff
            {
                continue;
            }
            direct_assets.insert(h.asset_id, h.market_value_usd);
            let prog_targets: Vec<String> = h
                .programs
                .iter()
                .filter(|p| c.program_id.is_none_or(|pid| pid == p.id_or_program()))
                .flat_map(|p| p.targets.iter().map(|t| t.hgnc_symbol.clone()))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            events.push(CatalystWindowEvent {
                catalyst_id: c.id,
                asset_id: h.asset_id,
                ticker: h.ticker.clone(),
                title: c.title.clone(),
                target_date: c.target_date,
                days_until: (c.target_date - today).num_days(),
                date_label: c.date_label.clone(),
                is_rival_indirect: false,
                shared_targets: prog_targets,
                nav_at_risk_pct: h_pct,
            });
        }
    }

    for r in rivals {
        let c = &r.catalyst;
        if c.outcome != CatalystOutcome::Upcoming || c.target_date < today || c.target_date > cutoff
        {
            continue;
        }
        let mut exposed_map: HashMap<AssetId, Decimal> = HashMap::new();
        for sym in &r.shared_targets {
            if let Some(list) = target_to_holdings.get(&sym.to_ascii_uppercase()) {
                for &(aid, val) in list {
                    exposed_map.insert(aid, val);
                    indirect_assets.insert(aid, val);
                }
            }
        }
        let exposed_usd: Decimal = exposed_map.values().copied().sum();
        if exposed_usd <= Decimal::ZERO {
            continue;
        }
        let exposed_pct = if total_nav_usd > Decimal::ZERO {
            (exposed_usd * dec!(100) / total_nav_usd).round_dp(1)
        } else {
            Decimal::ZERO
        };
        events.push(CatalystWindowEvent {
            catalyst_id: c.id,
            asset_id: r.asset_id,
            ticker: r.ticker.clone(),
            title: c.title.clone(),
            target_date: c.target_date,
            days_until: (c.target_date - today).num_days(),
            date_label: c.date_label.clone(),
            is_rival_indirect: true,
            shared_targets: r.shared_targets.clone(),
            nav_at_risk_pct: exposed_pct,
        });
    }

    events.sort_by(|a, b| {
        a.target_date
            .cmp(&b.target_date)
            .then_with(|| a.ticker.cmp(&b.ticker))
    });

    let direct_usd: Decimal = direct_assets.values().copied().sum();
    let indirect_usd: Decimal = indirect_assets.values().copied().sum();
    let direct_nav_pct = if total_nav_usd > Decimal::ZERO {
        (direct_usd * dec!(100) / total_nav_usd).round_dp(1)
    } else {
        Decimal::ZERO
    };
    let indirect_rival_nav_pct = if total_nav_usd > Decimal::ZERO {
        (indirect_usd * dec!(100) / total_nav_usd).round_dp(1)
    } else {
        Decimal::ZERO
    };

    CatalystWindowSummary {
        horizon_days,
        direct_nav_pct,
        indirect_rival_nav_pct,
        events,
    }
}

impl ProgramExposureInput {
    fn id_or_program(&self) -> DrugProgramId {
        self.program_id
    }
}

/// Compute full portfolio MoA concentration, effective independent biological bets,
/// structural biological overlap pairs, and 30/90/180-day catalyst windows.
pub fn compute_portfolio_moa_exposure(
    portfolio_id: PortfolioId,
    total_nav_usd: Decimal,
    holdings: &[HoldingMoaInput],
    rivals: &[RivalCatalystInput],
    today: NaiveDate,
) -> PortfolioMoaExposure {
    let mut by_target: BTreeMap<String, (String, Decimal, BTreeSet<AssetId>, BTreeSet<String>)> =
        BTreeMap::new();
    let mut by_pathway: BTreeMap<String, (String, Decimal, BTreeSet<AssetId>, BTreeSet<String>)> =
        BTreeMap::new();
    let mut by_modality: BTreeMap<String, (String, Decimal, BTreeSet<AssetId>, BTreeSet<String>)> =
        BTreeMap::new();
    let mut by_ta: BTreeMap<String, (String, Decimal, BTreeSet<AssetId>, BTreeSet<String>)> =
        BTreeMap::new();
    let mut target_to_holdings: HashMap<String, Vec<(AssetId, Decimal)>> = HashMap::new();

    let mut biotech_holdings: Vec<&HoldingMoaInput> = Vec::new();
    let mut biotech_nav_usd = Decimal::ZERO;

    for h in holdings {
        if h.market_value_usd <= Decimal::ZERO {
            continue;
        }
        let weights = active_program_weights(&h.programs);
        if weights.is_empty() {
            continue;
        }
        biotech_holdings.push(h);
        biotech_nav_usd += h.market_value_usd;

        let mut seen_targets_for_holding = HashSet::new();

        for (prog, w) in weights {
            let attributed = h.market_value_usd * w;

            // Modality bucket
            let mod_key = prog.modality.as_str().to_string();
            let mod_entry = by_modality.entry(mod_key).or_insert_with(|| {
                (
                    prog.modality.label().to_string(),
                    Decimal::ZERO,
                    BTreeSet::new(),
                    BTreeSet::new(),
                )
            });
            mod_entry.1 += attributed;
            mod_entry.2.insert(h.asset_id);
            mod_entry.3.insert(h.ticker.clone());

            // TA bucket
            let ta_key = prog.therapeutic_area.as_str().to_string();
            let ta_entry = by_ta.entry(ta_key).or_insert_with(|| {
                (
                    prog.therapeutic_area.label().to_string(),
                    Decimal::ZERO,
                    BTreeSet::new(),
                    BTreeSet::new(),
                )
            });
            ta_entry.1 += attributed;
            ta_entry.2.insert(h.asset_id);
            ta_entry.3.insert(h.ticker.clone());

            // Target & pathway buckets (split attributed value across targets on a bispecific/multi-target program)
            if !prog.targets.is_empty() {
                let per_target = attributed / Decimal::from(prog.targets.len() as i64);
                let mut prog_pathways: BTreeSet<String> = BTreeSet::new();

                for t in &prog.targets {
                    let sym = t.hgnc_symbol.trim().to_ascii_uppercase();
                    if sym.is_empty() {
                        continue;
                    }
                    let label = if t.target_name.trim().is_empty() {
                        sym.clone()
                    } else {
                        format!("{sym} — {}", t.target_name.trim())
                    };
                    let t_entry = by_target.entry(sym.clone()).or_insert_with(|| {
                        (label, Decimal::ZERO, BTreeSet::new(), BTreeSet::new())
                    });
                    t_entry.1 += per_target;
                    t_entry.2.insert(h.asset_id);
                    t_entry.3.insert(h.ticker.clone());

                    if seen_targets_for_holding.insert(sym.clone()) {
                        target_to_holdings
                            .entry(sym)
                            .or_default()
                            .push((h.asset_id, h.market_value_usd));
                    }

                    for pw in &t.pathways {
                        let clean = pw.trim();
                        if !clean.is_empty() {
                            prog_pathways.insert(clean.to_string());
                        }
                    }
                }

                if !prog_pathways.is_empty() {
                    let per_pw = attributed / Decimal::from(prog_pathways.len() as i64);
                    for pw in prog_pathways {
                        let pw_entry = by_pathway.entry(pw.clone()).or_insert_with(|| {
                            (pw, Decimal::ZERO, BTreeSet::new(), BTreeSet::new())
                        });
                        pw_entry.1 += per_pw;
                        pw_entry.2.insert(h.asset_id);
                        pw_entry.3.insert(h.ticker.clone());
                    }
                }
            }
        }
    }

    // Pairwise structural biological overlap
    let mut overlap_pairs = Vec::new();
    let mut pair_scores: HashMap<(AssetId, AssetId), Decimal> = HashMap::new();
    for i in 0..biotech_holdings.len() {
        for j in (i + 1)..biotech_holdings.len() {
            if let Some(pair) =
                compute_structural_biological_overlap(biotech_holdings[i], biotech_holdings[j])
            {
                pair_scores.insert((pair.asset_a_id, pair.asset_b_id), pair.overlap_score);
                overlap_pairs.push(pair);
            }
        }
    }
    overlap_pairs.sort_by(|a, b| {
        b.overlap_score
            .cmp(&a.overlap_score)
            .then_with(|| a.ticker_a.cmp(&b.ticker_a))
    });

    let effective_independent_bets =
        compute_effective_bets(&biotech_holdings, biotech_nav_usd, &pair_scores);

    let biotech_nav_pct = if total_nav_usd > Decimal::ZERO {
        (biotech_nav_usd * dec!(100) / total_nav_usd).round_dp(1)
    } else {
        Decimal::ZERO
    };

    let catalyst_windows = CatalystExposureWindows {
        days_30: build_catalyst_window(
            30,
            today,
            total_nav_usd,
            holdings,
            rivals,
            &target_to_holdings,
        ),
        days_90: build_catalyst_window(
            90,
            today,
            total_nav_usd,
            holdings,
            rivals,
            &target_to_holdings,
        ),
        days_180: build_catalyst_window(
            180,
            today,
            total_nav_usd,
            holdings,
            rivals,
            &target_to_holdings,
        ),
    };

    PortfolioMoaExposure {
        portfolio_id,
        total_nav_usd: total_nav_usd.round_dp(2),
        biotech_nav_usd: biotech_nav_usd.round_dp(2),
        biotech_nav_pct,
        effective_independent_bets,
        nominal_biotech_count: biotech_holdings.len(),
        by_target: finalize_buckets(by_target, total_nav_usd),
        by_pathway: finalize_buckets(by_pathway, total_nav_usd),
        by_modality: finalize_buckets(by_modality, total_nav_usd),
        by_ta: finalize_buckets(by_ta, total_nav_usd),
        catalyst_windows,
        overlap_pairs,
    }
}

/// Deterministic biological shock stress test against portfolio holdings.
pub fn simulate_biological_shock(
    total_nav_usd: Decimal,
    holdings: &[HoldingMoaInput],
    spec: &BiologicalShockSpec,
    post_miss_cash_haircut_pct: Decimal,
) -> BiologicalShockResult {
    let key_upper = spec.key.trim().to_ascii_uppercase();
    let key_lower = spec.key.trim().to_ascii_lowercase();
    let mut affected = Vec::new();
    let mut total_drawdown = Decimal::ZERO;

    let shock_label = match spec.kind {
        BiologicalShockKind::TargetFailure => format!("Target biology failure ({key_upper})"),
        BiologicalShockKind::ModalityWarning => format!("Modality FDA warning ({key_lower})"),
        BiologicalShockKind::RivalReadoutMiss => format!("Rival readout miss ({key_upper})"),
    };

    let haircut = (post_miss_cash_haircut_pct / dec!(100)).clamp(Decimal::ZERO, Decimal::ONE);

    for h in holdings {
        if h.market_value_usd <= Decimal::ZERO {
            continue;
        }
        let weights = active_program_weights(&h.programs);
        if weights.is_empty() {
            continue;
        }

        let mut hit_share = Decimal::ZERO;
        let mut reason = String::new();

        match spec.kind {
            BiologicalShockKind::TargetFailure => {
                for (p, w) in &weights {
                    if p.targets
                        .iter()
                        .any(|t| t.hgnc_symbol.eq_ignore_ascii_case(&key_upper))
                    {
                        hit_share += *w;
                    }
                }
                if hit_share > Decimal::ZERO {
                    reason = format!(
                        "Exposed to target {key_upper} ({:.0}% pipeline weight)",
                        hit_share * dec!(100)
                    );
                }
            }
            BiologicalShockKind::ModalityWarning => {
                for (p, w) in &weights {
                    if p.modality.as_str().eq_ignore_ascii_case(&key_lower)
                        || p.modality.label().eq_ignore_ascii_case(&key_lower)
                    {
                        hit_share += *w;
                    }
                }
                if hit_share > Decimal::ZERO {
                    reason = format!(
                        "Exposed to modality {key_lower} ({:.0}% pipeline weight; 30% class overhang)",
                        hit_share * dec!(100)
                    );
                }
            }
            BiologicalShockKind::RivalReadoutMiss => {
                let target_keys: Vec<&str> = key_upper
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                for (p, w) in &weights {
                    if p.targets.iter().any(|t| {
                        target_keys
                            .iter()
                            .any(|k| t.hgnc_symbol.eq_ignore_ascii_case(k))
                    }) {
                        hit_share += *w;
                    }
                }
                if hit_share > Decimal::ZERO {
                    reason = format!(
                        "Class read-through on {key_upper} ({:.0}% pipeline weight; 40% read-through haircut)",
                        hit_share * dec!(100)
                    );
                }
            }
        }

        if hit_share <= Decimal::ZERO {
            continue;
        }
        hit_share = hit_share.min(Decimal::ONE);

        let severity_mult = match spec.kind {
            BiologicalShockKind::TargetFailure => dec!(0.75),
            BiologicalShockKind::ModalityWarning => dec!(0.30),
            BiologicalShockKind::RivalReadoutMiss => dec!(0.40),
        };

        // Respect cash-floor cushion scaled by company net_cash/market_cap ratio.
        let base_drawdown = h.market_value_usd * hit_share * severity_mult;
        let max_equity_at_risk = h.cash_to_mcap_ratio.map(|ratio| {
            let clamped = ratio.clamp(Decimal::ZERO, Decimal::ONE);
            let floor = (h.market_value_usd * clamped * haircut).min(h.market_value_usd);
            (h.market_value_usd - floor).max(Decimal::ZERO)
        });
        let drawdown = match max_equity_at_risk {
            Some(cap) => base_drawdown.min(cap).round_dp(2),
            None => base_drawdown.round_dp(2),
        };
        if drawdown <= Decimal::ZERO {
            continue;
        }
        let drawdown_pct = (drawdown * dec!(100) / h.market_value_usd).round_dp(1);
        total_drawdown += drawdown;
        affected.push(ShockAffectedHolding {
            asset_id: h.asset_id,
            ticker: h.ticker.clone(),
            current_value_usd: h.market_value_usd.round_dp(2),
            drawdown_usd: drawdown,
            drawdown_pct,
            reason,
        });
    }

    affected.sort_by_key(|a| std::cmp::Reverse(a.drawdown_usd));
    let total_drawdown_pct = if total_nav_usd > Decimal::ZERO {
        (total_drawdown * dec!(100) / total_nav_usd).round_dp(2)
    } else {
        Decimal::ZERO
    };

    BiologicalShockResult {
        shock_label,
        total_drawdown_usd: total_drawdown.round_dp(2),
        total_drawdown_pct,
        affected_holdings: affected,
    }
}

/// Evaluate pre-trade biological overlap when adding `notional_usd` to `candidate`
/// in a portfolio, returning a concise warning if shared target/pathway concentration spikes.
pub fn evaluate_trade_moa_impact(
    portfolio_id: PortfolioId,
    total_nav_usd: Decimal,
    existing_holdings: &[HoldingMoaInput],
    candidate: &HoldingMoaInput,
    notional_usd: Decimal,
    today: NaiveDate,
) -> TradeMoaOverlapCheck {
    let added = notional_usd.max(Decimal::ZERO);
    let projected_nav = total_nav_usd + added;
    let proposed_weight_pct = if projected_nav > Decimal::ZERO {
        (added * dec!(100) / projected_nav).round_dp(1)
    } else {
        Decimal::ZERO
    };

    let mut overlapping_targets = BTreeSet::new();
    let mut overlapping_pathways = BTreeSet::new();

    for h in existing_holdings {
        if h.asset_id == candidate.asset_id || h.market_value_usd <= Decimal::ZERO {
            continue;
        }
        if let Some(pair) = compute_structural_biological_overlap(h, candidate)
            && !pair.opposite_action_neutralized
            && pair.overlap_score >= dec!(0.30)
        {
            for t in pair.shared_targets {
                overlapping_targets.insert(t);
            }
            for pw in pair.shared_pathways {
                overlapping_pathways.insert(pw);
            }
        }
    }

    // Build projected holdings list to compute projected target % NAV and N_eff.
    let mut projected: Vec<HoldingMoaInput> = existing_holdings.to_vec();
    if let Some(existing) = projected
        .iter_mut()
        .find(|h| h.asset_id == candidate.asset_id)
    {
        existing.market_value_usd += added;
    } else {
        let mut added_h = candidate.clone();
        added_h.market_value_usd = added;
        projected.push(added_h);
    }

    let proj_exposure =
        compute_portfolio_moa_exposure(portfolio_id, projected_nav, &projected, &[], today);

    let candidate_targets: BTreeSet<String> = candidate
        .programs
        .iter()
        .filter(|p| p.stage != ProgramStage::Discontinued)
        .flat_map(|p| p.targets.iter().map(|t| t.hgnc_symbol.to_ascii_uppercase()))
        .collect();

    let projected_target_nav_pct = proj_exposure
        .by_target
        .iter()
        .filter(|b| candidate_targets.contains(&b.key))
        .map(|b| b.nav_pct)
        .max();

    let ov_targets: Vec<String> = overlapping_targets.into_iter().collect();
    let ov_pathways: Vec<String> = overlapping_pathways.into_iter().collect();

    let high_target_conc = projected_target_nav_pct.is_some_and(|pct| pct >= dec!(12));
    let has_warning = !ov_targets.is_empty()
        || (!ov_pathways.is_empty() && proposed_weight_pct >= dec!(3))
        || high_target_conc;

    let warning_summary = if !ov_targets.is_empty() {
        let tgt_str = ov_targets.join(", ");
        let pct_str = projected_target_nav_pct
            .map(|p| format!(" -> {p}% NAV"))
            .unwrap_or_default();
        Some(format!(
            "Shares target {tgt_str} with existing holding(s){pct_str} (N_eff {}).",
            proj_exposure.effective_independent_bets
        ))
    } else if high_target_conc {
        Some(format!(
            "Concentrates single target to {}% NAV (N_eff {}).",
            projected_target_nav_pct.unwrap_or(Decimal::ZERO),
            proj_exposure.effective_independent_bets
        ))
    } else if !ov_pathways.is_empty() && has_warning {
        Some(format!(
            "Shares pathway {} with existing holding(s) (N_eff {}).",
            ov_pathways.join(", "),
            proj_exposure.effective_independent_bets
        ))
    } else {
        None
    };

    TradeMoaOverlapCheck {
        asset_id: candidate.asset_id,
        symbol: candidate.ticker.clone(),
        proposed_weight_pct,
        has_warning,
        warning_summary,
        overlapping_targets: ov_targets,
        overlapping_pathways: ov_pathways,
        projected_target_nav_pct,
        projected_effective_bets: proj_exposure.effective_independent_bets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_holding(
        ticker: &str,
        val: Decimal,
        target: &str,
        action: TargetActionType,
        pathway: &str,
    ) -> HoldingMoaInput {
        HoldingMoaInput {
            asset_id: AssetId::new(),
            ticker: ticker.into(),
            market_value_usd: val,
            cash_to_mcap_ratio: Some(dec!(0.30)),
            programs: vec![ProgramExposureInput {
                program_id: DrugProgramId::new(),
                name: format!("{ticker}-101"),
                modality: DrugModality::SmallMolecule,
                therapeutic_area: TherapeuticArea::Cardiometabolic,
                stage: ProgramStage::Phase2,
                is_lead: true,
                estimated_value_usd: Some(dec!(500_000_000)),
                targets: vec![ProgramTargetExposureInput {
                    hgnc_symbol: target.into(),
                    target_name: target.into(),
                    action_type: action,
                    pathways: vec![pathway.into()],
                }],
            }],
            upcoming_catalysts: Vec::new(),
        }
    }

    #[test]
    fn opposite_target_actions_yield_zero_structural_overlap() {
        let agonist = make_holding(
            "AG",
            dec!(50_000),
            "GLP1R",
            TargetActionType::Agonist,
            "Incretin",
        );
        let antagonist = make_holding(
            "ANT",
            dec!(50_000),
            "GLP1R",
            TargetActionType::Antagonist,
            "Incretin",
        );

        let pair = compute_structural_biological_overlap(&agonist, &antagonist).expect("pair");
        assert_eq!(pair.overlap_score, dec!(0.00));
        assert!(pair.opposite_action_neutralized);

        let exp = compute_portfolio_moa_exposure(
            PortfolioId::new(),
            dec!(100_000),
            &[agonist, antagonist],
            &[],
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
        );
        // Zero overlap across two equal-weight bets => N_eff = 2.00
        assert_eq!(exp.effective_independent_bets, dec!(2.00));
    }

    #[test]
    fn same_target_same_action_reduces_effective_bets_and_triggers_trade_warning() {
        let a = make_holding(
            "VKTX",
            dec!(50_000),
            "GLP1R",
            TargetActionType::Agonist,
            "Incretin",
        );
        let b = make_holding(
            "GPCR",
            dec!(50_000),
            "GLP1R",
            TargetActionType::Agonist,
            "Incretin",
        );
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let pid = PortfolioId::new();

        let exp =
            compute_portfolio_moa_exposure(pid, dec!(100_000), &[a.clone(), b.clone()], &[], today);
        // R = [[1, 0.85], [0.85, 1]] with w = [0.5, 0.5] => denom = 0.25*(1+1+1.70) = 0.925 => N_eff = 1.08
        assert_eq!(exp.effective_independent_bets, dec!(1.08));

        let check = evaluate_trade_moa_impact(pid, dec!(50_000), &[a], &b, dec!(25_000), today);
        assert!(check.has_warning);
        assert_eq!(check.overlapping_targets, vec!["GLP1R"]);
    }

    #[test]
    fn biological_shock_computes_drawdown() {
        let a = make_holding(
            "VKTX",
            dec!(60_000),
            "GLP1R",
            TargetActionType::Agonist,
            "Incretin",
        );
        let b = make_holding(
            "VRTX",
            dec!(40_000),
            "CFTR",
            TargetActionType::Modulator,
            "IonChannel",
        );
        let res = simulate_biological_shock(
            dec!(100_000),
            &[a, b],
            &BiologicalShockSpec {
                kind: BiologicalShockKind::TargetFailure,
                key: "GLP1R".into(),
            },
            dec!(65),
        );
        assert_eq!(res.affected_holdings.len(), 1);
        assert_eq!(res.affected_holdings[0].ticker, "VKTX");
        assert_eq!(res.affected_holdings[0].drawdown_usd, dec!(45_000.00));
        assert_eq!(res.affected_holdings[0].drawdown_pct, dec!(75.0));
        assert_eq!(res.total_drawdown_usd, dec!(45_000.00));
        assert_eq!(res.total_drawdown_pct, dec!(45.00));
    }
}
