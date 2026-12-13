//! Phase 9C Feature #10 deterministic engine:
//! 1. Event-Driven Shockwave Hunter (`scan_readout_shockwave`)
//! 2. Big Pharma Shelf-Arbitrage Provenance Auditor (`evaluate_shelf_arbitrage`)
//!
//! 100% pure deterministic Rust — zero I/O, zero LLM, `Decimal` arithmetic only.

use std::collections::BTreeSet;

use rust_decimal::Decimal;
use rust_decimal::dec;

use crate::domain::research::ProgramStage;
use crate::domain::shockwave_arbitrage::{
    NonScientificDriver, ProvenanceEvidence, ProvenanceSignalSource, ReadoutOutcome,
    ShelfArbitrageReport, ShelfProvenanceInput, ShelvingReason, ShockwaveEventInput,
    ShockwavePeerAssessment, ShockwavePeerClassification, ShockwavePeerInput, ShockwaveScanReport,
    TargetPathwayOverlap,
};

// ---------------------------------------------------------------------------
// Seeded Big Pharma Registry
// ---------------------------------------------------------------------------

struct BigPharmaEntry {
    canonical: &'static str,
    sponsor_aliases: &'static [&'static str],
    code_prefixes: &'static [&'static str],
}

const BIG_PHARMA_REGISTRY: &[BigPharmaEntry] = &[
    BigPharmaEntry {
        canonical: "Pfizer",
        sponsor_aliases: &[
            "pfizer",
            "wyeth",
            "seagen",
            "hospira",
            "arena pharmaceuticals",
        ],
        code_prefixes: &["PF-", "PF ", "CP-"],
    },
    BigPharmaEntry {
        canonical: "Roche",
        sponsor_aliases: &["roche", "hoffmann-la roche", "genentech", "chugai"],
        code_prefixes: &["RO", "RG"],
    },
    BigPharmaEntry {
        canonical: "Novartis",
        sponsor_aliases: &["novartis", "sandoz", "ciba-geigy"],
        code_prefixes: &["NVP-", "NVP ", "LJM", "LOU", "CFZ"],
    },
    BigPharmaEntry {
        canonical: "BMS",
        sponsor_aliases: &[
            "bristol-myers squibb",
            "bristol myers squibb",
            "bms",
            "celgene",
            "mirati",
        ],
        code_prefixes: &["BMS-", "BMS ", "CC-"],
    },
    BigPharmaEntry {
        canonical: "Merck",
        sponsor_aliases: &[
            "merck & co",
            "merck sharp & dohme",
            "merck sharp and dohme",
            "msd",
            "schering-plough",
            "merck",
        ],
        code_prefixes: &["MK-", "MK ", "SCH-"],
    },
    BigPharmaEntry {
        canonical: "AstraZeneca",
        sponsor_aliases: &["astrazeneca", "astra zeneca", "medimmune", "alexion"],
        code_prefixes: &["AZD", "MEDI"],
    },
    BigPharmaEntry {
        canonical: "Sanofi",
        sponsor_aliases: &["sanofi", "sanofi-aventis", "genzyme"],
        code_prefixes: &["SAR", "GZ"],
    },
    BigPharmaEntry {
        canonical: "GSK",
        sponsor_aliases: &[
            "glaxosmithkline",
            "glaxo smith kline",
            "gsk",
            "glaxo wellcome",
            "smithkline beecham",
        ],
        code_prefixes: &["GSK", "GW", "SB-"],
    },
    BigPharmaEntry {
        canonical: "Eli Lilly",
        sponsor_aliases: &["eli lilly", "lilly", "loxo oncology"],
        code_prefixes: &["LY"],
    },
    BigPharmaEntry {
        canonical: "AbbVie",
        sponsor_aliases: &["abbvie", "abbott laboratories", "allergan", "pharmacyclics"],
        code_prefixes: &["ABBV-", "ABBV ", "ABT-"],
    },
    BigPharmaEntry {
        canonical: "J&J / Janssen",
        sponsor_aliases: &[
            "johnson & johnson",
            "johnson and johnson",
            "janssen",
            "j&j",
            "actelion",
            "centocor",
        ],
        code_prefixes: &["JNJ-", "JNJ "],
    },
    BigPharmaEntry {
        canonical: "Amgen",
        sponsor_aliases: &["amgen", "horizon therapeutics", "immunex"],
        code_prefixes: &["AMG", "AMG-", "AMG "],
    },
    BigPharmaEntry {
        canonical: "Takeda",
        sponsor_aliases: &["takeda", "shire", "millennium pharmaceuticals"],
        code_prefixes: &["TAK-", "TAK ", "MLN"],
    },
    BigPharmaEntry {
        canonical: "Biogen",
        sponsor_aliases: &["biogen", "biogen idec"],
        code_prefixes: &["BIIB"],
    },
    BigPharmaEntry {
        canonical: "Gilead",
        sponsor_aliases: &["gilead", "kite pharma", "immunomedics"],
        code_prefixes: &["GS-", "GS "],
    },
    BigPharmaEntry {
        canonical: "Boehringer Ingelheim",
        sponsor_aliases: &["boehringer ingelheim", "boehringer"],
        code_prefixes: &["BI-", "BI "],
    },
    BigPharmaEntry {
        canonical: "Bayer",
        sponsor_aliases: &["bayer", "bayer healthcare", "bayer ag"],
        code_prefixes: &["BAY-", "BAY "],
    },
];

/// Match a sponsor/company/assignor name against the seeded Big Pharma registry.
/// Uses token-boundary checks to avoid false substring matches (e.g. "bms" in "limbs").
pub fn match_big_pharma_sponsor(name: &str) -> Option<&'static str> {
    let normalized = name.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }

    for entry in BIG_PHARMA_REGISTRY {
        for alias in entry.sponsor_aliases {
            if contains_phrase_boundary(&normalized, alias) {
                return Some(entry.canonical);
            }
        }
    }
    None
}

/// Match an internal compound code / synonym (e.g. `PF-06821497`, `AZD5363`, `LY3502970`)
/// against seeded Big Pharma compound code prefixes.
///
/// Requires the prefix to be immediately followed by an optional hyphen/space and
/// at least two ASCII digits so regular English words never trigger false positives.
pub fn match_big_pharma_code_prefix(synonym: &str) -> Option<&'static str> {
    let upper = synonym.trim().to_ascii_uppercase();
    if upper.len() < 4 {
        return None;
    }

    for entry in BIG_PHARMA_REGISTRY {
        for prefix in entry.code_prefixes {
            if let Some(rest) = upper.strip_prefix(prefix) {
                let rest = rest.trim_start_matches(['-', ' ']);
                let leading_digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
                if leading_digits >= 2 {
                    return Some(entry.canonical);
                }
                // Also handle alphanumeric codes like NVP-BKM120 or NVP-BEZ235
                if (prefix == &"NVP-" || prefix == &"NVP ")
                    && rest.len() >= 5
                    && rest.bytes().filter(|b| b.is_ascii_digit()).count() >= 3
                {
                    return Some(entry.canonical);
                }
            }
        }
    }
    None
}

fn contains_phrase_boundary(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs_start = start + pos;
        let abs_end = abs_start + needle.len();
        let left_ok = abs_start == 0
            || !haystack[..abs_start]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        let right_ok = abs_end == haystack.len()
            || !haystack[abs_end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
        let step = haystack[abs_start..]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
        start = abs_start + step;
    }
    false
}

fn clamp_score(value: Decimal) -> Decimal {
    value.max(Decimal::ZERO).min(dec!(100)).round_dp(2)
}

// ---------------------------------------------------------------------------
// Part A: Event-Driven Shockwave Hunter
// ---------------------------------------------------------------------------

/// Scan peer programs following a catalyst clinical readout event to identify
/// sympathy-crash mispricings, validation tailwinds, or mechanistic read-through risk.
pub fn scan_readout_shockwave(input: &ShockwaveEventInput) -> ShockwaveScanReport {
    let mut assessments: Vec<ShockwavePeerAssessment> = input
        .peers
        .iter()
        .map(|peer| assess_peer(input, peer))
        .collect();

    assessments.sort_by(|a, b| {
        b.shockwave_alpha_score
            .cmp(&a.shockwave_alpha_score)
            .then_with(|| {
                b.selectivity_mismatch_score
                    .cmp(&a.selectivity_mismatch_score)
            })
            .then_with(|| a.ticker.cmp(&b.ticker))
    });

    let mut sympathy_crash_count = 0;
    let mut validation_tailwind_count = 0;
    let mut read_through_risk_count = 0;
    let mut neutral_peer_count = 0;

    for a in &assessments {
        match a.classification {
            ShockwavePeerClassification::SympathyCrashOpportunity => sympathy_crash_count += 1,
            ShockwavePeerClassification::ValidationTailwind => validation_tailwind_count += 1,
            ShockwavePeerClassification::ReadThroughRisk => read_through_risk_count += 1,
            ShockwavePeerClassification::NeutralPeer => neutral_peer_count += 1,
        }
    }

    let top_alpha_opportunity = assessments
        .iter()
        .find(|a| {
            matches!(
                a.classification,
                ShockwavePeerClassification::SympathyCrashOpportunity
                    | ShockwavePeerClassification::ValidationTailwind
            )
        })
        .map(|a| a.ticker.clone());

    ShockwaveScanReport {
        event_ticker: input.event_ticker.clone(),
        event_program: input.event_program.clone(),
        target: input.target.clone(),
        pathway: input.pathway.clone(),
        indication: input.indication.clone(),
        outcome: input.outcome,
        sympathy_crash_count,
        validation_tailwind_count,
        read_through_risk_count,
        neutral_peer_count,
        top_alpha_opportunity,
        assessments,
    }
}

fn assess_peer(event: &ShockwaveEventInput, peer: &ShockwavePeerInput) -> ShockwavePeerAssessment {
    let mut rationale = Vec::new();
    let selectivity_mismatch_score = compute_selectivity_mismatch(event, peer, &mut rationale);

    let sold_off = peer.stock_drawdown_pct <= dec!(-5);
    let modality_differs = peer.modality != event.event_modality;
    let pk_differs = peer.delivery_pk != event.event_delivery_pk;

    let classification = match event.outcome {
        ReadoutOutcome::PositiveEfficacy => match peer.target_overlap {
            TargetPathwayOverlap::ExactTarget | TargetPathwayOverlap::SameTargetDistinctBinding => {
                rationale.push(format!(
                    "Positive readout on {} de-risks target biology for {} ({}).",
                    event.target, peer.program_name, peer.ticker
                ));
                ShockwavePeerClassification::ValidationTailwind
            }
            TargetPathwayOverlap::SamePathwayUpstreamDownstream => {
                rationale.push(format!(
                    "Positive readout validates the {} pathway; peer targets an adjacent pathway node.",
                    event.pathway
                ));
                ShockwavePeerClassification::ValidationTailwind
            }
            TargetPathwayOverlap::RelatedIndicationDistinctTarget => {
                rationale.push(
                    "Distinct molecular target in same indication; limited direct mechanistic read-through."
                        .to_string(),
                );
                ShockwavePeerClassification::NeutralPeer
            }
        },

        ReadoutOutcome::OffTargetSafetyBlowup => {
            if selectivity_mismatch_score >= dec!(40) && sold_off {
                rationale.push(format!(
                    "Sympathy selloff ({:.1}%) despite strong selectivity/modality insulation (mismatch score {:.1}/100) from {}'s off-target toxicity.",
                    peer.stock_drawdown_pct, selectivity_mismatch_score, event.event_program
                ));
                ShockwavePeerClassification::SympathyCrashOpportunity
            } else if selectivity_mismatch_score < dec!(25)
                && peer.target_overlap == TargetPathwayOverlap::ExactTarget
                && !modality_differs
            {
                rationale.push(
                    "Shares exact target, modality, and low selectivity differentiation — elevated off-target class read-through risk."
                        .to_string(),
                );
                ShockwavePeerClassification::ReadThroughRisk
            } else {
                rationale.push(
                    "No actionable sympathy dislocation or direct off-target class liability."
                        .to_string(),
                );
                ShockwavePeerClassification::NeutralPeer
            }
        }

        ReadoutOutcome::PkFormulationFailure => {
            if (pk_differs || modality_differs || selectivity_mismatch_score >= dec!(35))
                && sold_off
            {
                rationale.push(format!(
                    "Sympathy selloff ({:.1}%) despite distinct delivery/PK or modality profile ({}, {}) insulating against {}'s PK/formulation failure.",
                    peer.stock_drawdown_pct,
                    peer.delivery_pk.label(),
                    peer.modality.label(),
                    event.event_program
                ));
                ShockwavePeerClassification::SympathyCrashOpportunity
            } else if !pk_differs
                && !modality_differs
                && peer.target_overlap == TargetPathwayOverlap::ExactTarget
            {
                rationale.push(
                    "Shares exact target, modality, and delivery/PK profile with failed readout — direct PK read-through risk."
                        .to_string(),
                );
                ShockwavePeerClassification::ReadThroughRisk
            } else {
                rationale.push(
                    "PK/formulation failure does not create an actionable dislocation for this peer."
                        .to_string(),
                );
                ShockwavePeerClassification::NeutralPeer
            }
        }

        ReadoutOutcome::OnTargetSafetyBlowup => {
            let tissue_insulated = pk_differs && peer.delivery_pk.is_tissue_restricted();
            if peer.target_overlap == TargetPathwayOverlap::ExactTarget && !pk_differs {
                rationale.push(format!(
                    "Exact target ({}) and identical systemic delivery/PK ({}) — directly exposed to on-target mechanism toxicity.",
                    event.target,
                    peer.delivery_pk.label()
                ));
                ShockwavePeerClassification::ReadThroughRisk
            } else if peer.target_overlap == TargetPathwayOverlap::SameTargetDistinctBinding
                && !pk_differs
                && selectivity_mismatch_score < dec!(45)
            {
                rationale.push(
                    "Same target with shared delivery/PK exposes peer to on-target safety read-through."
                        .to_string(),
                );
                ShockwavePeerClassification::ReadThroughRisk
            } else if (matches!(
                peer.target_overlap,
                TargetPathwayOverlap::RelatedIndicationDistinctTarget
                    | TargetPathwayOverlap::SamePathwayUpstreamDownstream
            ) || tissue_insulated
                || (pk_differs && selectivity_mismatch_score >= dec!(45)))
                && sold_off
            {
                rationale.push(format!(
                    "Blanket indication selloff ({:.1}%) hit peer despite pathway/tissue-restriction insulation from on-target toxicity.",
                    peer.stock_drawdown_pct
                ));
                ShockwavePeerClassification::SympathyCrashOpportunity
            } else {
                rationale.push(
                    "Partial insulation from on-target safety blowup without a sympathy crash dislocation."
                        .to_string(),
                );
                ShockwavePeerClassification::NeutralPeer
            }
        }

        ReadoutOutcome::EfficacyFailure => {
            if peer.target_overlap == TargetPathwayOverlap::ExactTarget
                && ((!modality_differs && !pk_differs) || selectivity_mismatch_score < dec!(35))
            {
                rationale.push(format!(
                    "Exact target ({}) efficacy miss with insufficient modality/PK differentiation — high biological read-through risk.",
                    event.target
                ));
                ShockwavePeerClassification::ReadThroughRisk
            } else if selectivity_mismatch_score >= dec!(45) && sold_off {
                rationale.push(format!(
                    "Sympathy selloff ({:.1}%) despite strong mechanistic/delivery differentiation (mismatch score {:.1}/100) from failed efficacy readout.",
                    peer.stock_drawdown_pct, selectivity_mismatch_score
                ));
                ShockwavePeerClassification::SympathyCrashOpportunity
            } else {
                rationale.push(
                    "Efficacy failure read-through is muted; no sympathy-crash dislocation detected."
                        .to_string(),
                );
                ShockwavePeerClassification::NeutralPeer
            }
        }
    };

    let shockwave_alpha_score =
        compute_shockwave_alpha_score(classification, peer, selectivity_mismatch_score);

    ShockwavePeerAssessment {
        ticker: peer.ticker.clone(),
        company_name: peer.company_name.clone(),
        program_name: peer.program_name.clone(),
        classification,
        stock_drawdown_pct: peer.stock_drawdown_pct,
        selectivity_mismatch_score,
        shockwave_alpha_score,
        mechanistic_rationale: rationale,
    }
}

fn compute_selectivity_mismatch(
    event: &ShockwaveEventInput,
    peer: &ShockwavePeerInput,
    rationale: &mut Vec<String>,
) -> Decimal {
    let mut score = Decimal::ZERO;

    // 1. Quantitative selectivity fold advantage (up to 45 pts)
    match (peer.selectivity_ratio, event.event_selectivity_ratio) {
        (Some(peer_sel), Some(event_sel)) if event_sel > Decimal::ZERO => {
            let fold_advantage = peer_sel / event_sel;
            let pts = if fold_advantage >= dec!(20) {
                dec!(45)
            } else if fold_advantage >= dec!(10) {
                dec!(35)
            } else if fold_advantage >= dec!(5) {
                dec!(25)
            } else if fold_advantage >= dec!(2) {
                dec!(12)
            } else {
                Decimal::ZERO
            };
            if pts > Decimal::ZERO {
                rationale.push(format!(
                    "Selectivity advantage: {:.1}x vs readout drug's {:.1}x ({:.1}-fold cleaner selectivity profile).",
                    peer_sel, event_sel, fold_advantage
                ));
            }
            score += pts;
        }
        (Some(peer_sel), None) => {
            let pts = if peer_sel >= dec!(100) {
                dec!(40)
            } else if peer_sel >= dec!(30) {
                dec!(30)
            } else if peer_sel >= dec!(10) {
                dec!(18)
            } else {
                Decimal::ZERO
            };
            if pts > Decimal::ZERO {
                rationale.push(format!(
                    "High absolute selectivity ratio ({:.1}x) reduces off-target liability.",
                    peer_sel
                ));
            }
            score += pts;
        }
        _ => {}
    }

    // 2. Modality differentiation (25 pts)
    if peer.modality != event.event_modality {
        score += dec!(25);
        rationale.push(format!(
            "Distinct modality: {} vs readout drug's {}.",
            peer.modality.label(),
            event.event_modality.label()
        ));
    }

    // 3. Delivery / PK profile differentiation (20 pts, +5 if tissue-restricted)
    if peer.delivery_pk != event.event_delivery_pk {
        let pk_pts = if peer.delivery_pk.is_tissue_restricted() {
            dec!(25)
        } else {
            dec!(20)
        };
        score += pk_pts;
        rationale.push(format!(
            "Distinct delivery/PK profile: {} vs readout drug's {}.",
            peer.delivery_pk.label(),
            event.event_delivery_pk.label()
        ));
    }

    // 4. Target / binding-site overlap differentiation (up to 25 pts)
    match peer.target_overlap {
        TargetPathwayOverlap::RelatedIndicationDistinctTarget => {
            score += dec!(25);
            rationale.push(format!(
                "Distinct molecular target ({} vs {}) within {}.",
                peer.target, event.target, event.indication
            ));
        }
        TargetPathwayOverlap::SamePathwayUpstreamDownstream => {
            score += dec!(15);
            rationale.push(format!(
                "Different node ({}) along the {} pathway.",
                peer.target, event.pathway
            ));
        }
        TargetPathwayOverlap::SameTargetDistinctBinding => {
            score += dec!(10);
            rationale.push(format!(
                "Same target ({}) with distinct binding mode / isoform selectivity.",
                peer.target
            ));
        }
        TargetPathwayOverlap::ExactTarget => {}
    }

    clamp_score(score)
}

fn compute_shockwave_alpha_score(
    classification: ShockwavePeerClassification,
    peer: &ShockwavePeerInput,
    selectivity_mismatch_score: Decimal,
) -> Decimal {
    match classification {
        ShockwavePeerClassification::SympathyCrashOpportunity => {
            // 55% weight on mechanistic insulation + up to 45 pts from drawdown dislocation (saturates at -40%)
            let insulation_component = selectivity_mismatch_score * dec!(0.55);
            let drawdown_magnitude = (-peer.stock_drawdown_pct).max(Decimal::ZERO).min(dec!(40));
            let dislocation_component = drawdown_magnitude * dec!(1.125);
            clamp_score(insulation_component + dislocation_component)
        }
        ShockwavePeerClassification::ValidationTailwind => {
            let overlap_base = match peer.target_overlap {
                TargetPathwayOverlap::ExactTarget
                | TargetPathwayOverlap::SameTargetDistinctBinding => dec!(45),
                TargetPathwayOverlap::SamePathwayUpstreamDownstream => dec!(32),
                TargetPathwayOverlap::RelatedIndicationDistinctTarget => dec!(15),
            };
            let diff_bonus = selectivity_mismatch_score * dec!(0.45);
            // Reward peers where the market has not yet priced in the validation tailwind
            let market_adj = if peer.stock_drawdown_pct <= dec!(5) {
                dec!(10)
            } else if peer.stock_drawdown_pct >= dec!(25) {
                dec!(-10)
            } else {
                Decimal::ZERO
            };
            clamp_score(overlap_base + diff_bonus + market_adj)
        }
        ShockwavePeerClassification::ReadThroughRisk => Decimal::ZERO,
        ShockwavePeerClassification::NeutralPeer => {
            clamp_score((selectivity_mismatch_score * dec!(0.20)).min(dec!(25)))
        }
    }
}

// ---------------------------------------------------------------------------
// Part B: Big Pharma Shelf-Arbitrage Provenance Auditor
// ---------------------------------------------------------------------------

/// Audit ancestral Big Pharma provenance, classify shelving reason, and compute
/// a deterministic 0–100 `shelf_arbitrage_score`.
pub fn evaluate_shelf_arbitrage(input: &ShelfProvenanceInput) -> ShelfArbitrageReport {
    let mut matched_evidence = Vec::new();
    let mut ancestral_set = BTreeSet::new();
    let mut signal_sources = BTreeSet::new();

    // 1. PubChem synonyms matching Big Pharma internal compound code prefixes
    for syn in &input.synonyms {
        if let Some(canonical) = match_big_pharma_code_prefix(syn) {
            ancestral_set.insert(canonical.to_string());
            signal_sources.insert(ProvenanceSignalSource::PubChemSynonym);
            matched_evidence.push(ProvenanceEvidence {
                source: ProvenanceSignalSource::PubChemSynonym,
                matched_sponsor: syn.clone(),
                canonical_big_pharma: canonical.to_string(),
                identifier: syn.clone(),
                detail: format!(
                    "PubChem synonym '{syn}' matches {canonical} internal compound code."
                ),
            });
        }
    }

    // 2. Historical ClinicalTrials.gov records (lead sponsor, collaborators, otherNames)
    for trial in &input.prior_trials {
        if let Some(canonical) = match_big_pharma_sponsor(&trial.lead_sponsor) {
            ancestral_set.insert(canonical.to_string());
            signal_sources.insert(ProvenanceSignalSource::ClinicalTrialsPriorSponsor);
            matched_evidence.push(ProvenanceEvidence {
                source: ProvenanceSignalSource::ClinicalTrialsPriorSponsor,
                matched_sponsor: trial.lead_sponsor.clone(),
                canonical_big_pharma: canonical.to_string(),
                identifier: trial.nct_id.clone(),
                detail: format!(
                    "Historical trial {} ({}) led by {} ({}).",
                    trial.nct_id,
                    trial.max_phase.as_str(),
                    trial.lead_sponsor,
                    canonical
                ),
            });
        }
        for collab in &trial.collaborators {
            if let Some(canonical) = match_big_pharma_sponsor(collab) {
                ancestral_set.insert(canonical.to_string());
                signal_sources.insert(ProvenanceSignalSource::ClinicalTrialsPriorSponsor);
                matched_evidence.push(ProvenanceEvidence {
                    source: ProvenanceSignalSource::ClinicalTrialsPriorSponsor,
                    matched_sponsor: collab.clone(),
                    canonical_big_pharma: canonical.to_string(),
                    identifier: trial.nct_id.clone(),
                    detail: format!(
                        "Historical trial {} listed {} ({}) as collaborator.",
                        trial.nct_id, collab, canonical
                    ),
                });
            }
        }
        for other_name in &trial.other_names {
            if let Some(canonical) = match_big_pharma_code_prefix(other_name) {
                ancestral_set.insert(canonical.to_string());
                signal_sources.insert(ProvenanceSignalSource::ClinicalTrialsOtherName);
                matched_evidence.push(ProvenanceEvidence {
                    source: ProvenanceSignalSource::ClinicalTrialsOtherName,
                    matched_sponsor: other_name.clone(),
                    canonical_big_pharma: canonical.to_string(),
                    identifier: trial.nct_id.clone(),
                    detail: format!(
                        "CT.gov otherName '{other_name}' in {} traces to {canonical}.",
                        trial.nct_id
                    ),
                });
            }
        }
    }

    // 3. USPTO Patent Assignment transfer chain
    for hop in &input.patent_transfers {
        if let Some(canonical) = match_big_pharma_sponsor(&hop.assignor) {
            ancestral_set.insert(canonical.to_string());
            signal_sources.insert(ProvenanceSignalSource::UsptoPatentAssignment);
            matched_evidence.push(ProvenanceEvidence {
                source: ProvenanceSignalSource::UsptoPatentAssignment,
                matched_sponsor: hop.assignor.clone(),
                canonical_big_pharma: canonical.to_string(),
                identifier: hop.patent_or_application_id.clone(),
                detail: format!(
                    "USPTO assignment on {} transferred from {} ({}) to {}.",
                    hop.patent_or_application_id, hop.assignor, canonical, hop.assignee
                ),
            });
        }
    }

    // 4. PubChem InChIKey chemical identity anchor when Big Pharma lineage is present
    if let Some(inchikey) = input
        .inchikey
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        && let Some(first_pharma) = ancestral_set.iter().next().cloned()
    {
        signal_sources.insert(ProvenanceSignalSource::PubChemInchiKey);
        matched_evidence.push(ProvenanceEvidence {
            source: ProvenanceSignalSource::PubChemInchiKey,
            matched_sponsor: first_pharma.clone(),
            canonical_big_pharma: first_pharma,
            identifier: inchikey.to_string(),
            detail: format!(
                "InChIKey {inchikey} anchors chemical identity across ancestral Big Pharma records."
            ),
        });
    }

    let big_pharma_origin_detected = !ancestral_set.is_empty();
    let ancestral_big_pharma: Vec<String> = ancestral_set.into_iter().collect();

    // 5. Classify shelving reason from notes + CT.gov whyStopped fields
    let mut text_corpus: Vec<String> = input.shelving_notes.clone();
    for trial in &input.prior_trials {
        if let Some(why) = &trial.why_stopped
            && !why.trim().is_empty()
        {
            text_corpus.push(why.clone());
        }
    }
    let (shelving_reason, non_scientific_drivers) = classify_shelving_reason(&text_corpus);

    // 6. Infer highest de-risked clinical phase at shelving
    let highest_derisked_phase = input.highest_derisked_phase_at_shelving.unwrap_or_else(|| {
        input
            .prior_trials
            .iter()
            .map(|t| t.max_phase)
            .max_by_key(|p| p.rank())
            .unwrap_or(input.current_stage)
    });

    // 7. Compute deterministic 0–100 shelf_arbitrage_score + rationale
    let mut rationale = Vec::new();
    let shelf_arbitrage_score = if shelving_reason == ShelvingReason::ScientificFailure {
        rationale.push(
            "Shelved due to scientific failure (efficacy miss or unmanageable safety/toxicity) — severely penalized as a shelf-arbitrage candidate."
                .to_string(),
        );
        if big_pharma_origin_detected {
            dec!(10)
        } else {
            dec!(5)
        }
    } else {
        let mut score = Decimal::ZERO;

        if big_pharma_origin_detected {
            score += dec!(25);
            let extra_sources = signal_sources.len().saturating_sub(1).min(3) as i64;
            score += Decimal::from(extra_sources * 5);
            rationale.push(format!(
                "Confirmed ancestral Big Pharma origin ({}) corroborated by {} provenance channel(s).",
                ancestral_big_pharma.join(", "),
                signal_sources.len()
            ));
        } else {
            rationale.push(
                "No ancestral Big Pharma provenance detected across PubChem, CT.gov, or USPTO records."
                    .to_string(),
            );
        }

        match shelving_reason {
            ShelvingReason::NonScientificShelving => {
                score += dec!(30);
                let driver_labels: Vec<&str> =
                    non_scientific_drivers.iter().map(|d| d.as_str()).collect();
                rationale.push(format!(
                    "Non-scientific shelving confirmed ({}) — biological thesis remains intact.",
                    driver_labels.join(", ")
                ));
            }
            ShelvingReason::Unknown => {
                score += dec!(10);
                rationale.push(
                    "Shelving reason is undisclosed/unknown — verify historical Phase 1/2 readouts before underwriting."
                        .to_string(),
                );
            }
            ShelvingReason::ScientificFailure => unreachable!(),
        }

        let phase_pts = match highest_derisked_phase {
            ProgramStage::Phase2
            | ProgramStage::Phase2_3
            | ProgramStage::Phase3
            | ProgramStage::Filed
            | ProgramStage::Approved => dec!(20),
            ProgramStage::Phase1_2 => dec!(17),
            ProgramStage::Phase1 => dec!(10),
            ProgramStage::Preclinical | ProgramStage::Discontinued => dec!(3),
        };
        score += phase_pts;
        rationale.push(format!(
            "Highest de-risked stage at shelving: {} (+{} pts).",
            highest_derisked_phase.as_str(),
            phase_pts
        ));

        if input.is_focused_biotech_acquirer {
            score += dec!(10);
            rationale.push(format!(
                "Acquired/in-licensed by focused biotech sponsor ({}) with dedicated capital and execution focus.",
                input.current_sponsor
            ));
        }

        clamp_score(score)
    };

    ShelfArbitrageReport {
        current_ticker: input.current_ticker.clone(),
        current_sponsor: input.current_sponsor.clone(),
        program_name: input.program_name.clone(),
        big_pharma_origin_detected,
        ancestral_big_pharma,
        matched_evidence,
        shelving_reason,
        non_scientific_drivers,
        highest_derisked_phase,
        shelf_arbitrage_score,
        rationale,
    }
}

fn classify_shelving_reason(corpus: &[String]) -> (ShelvingReason, Vec<NonScientificDriver>) {
    let mut scientific_failure_hit = false;
    let mut drivers = BTreeSet::new();

    const SCIENTIFIC_KEYWORDS: &[&str] = &[
        "futility",
        "failed to meet primary",
        "did not meet primary",
        "missed primary",
        "lack of efficacy",
        "insufficient efficacy",
        "efficacy miss",
        "efficacy failure",
        "on-target toxicity",
        "unmanageable toxicity",
        "dose-limiting toxicity",
        "safety signal",
        "hepatotoxicity",
        "cardiotoxicity",
        "clinical hold",
        "unfavorable benefit-risk",
        "unfavorable risk-benefit",
    ];

    const NEGATION_PHRASES: &[&str] = &[
        "not due to safety",
        "not related to safety",
        "not due to efficacy",
        "not related to efficacy",
        "no safety or efficacy",
        "not for safety or efficacy",
        "not based on safety",
    ];

    for raw in corpus {
        let lower = raw.to_ascii_lowercase();
        if lower.trim().is_empty() {
            continue;
        }

        let safety_efficacy_negated = NEGATION_PHRASES.iter().any(|p| lower.contains(p));
        if safety_efficacy_negated {
            drivers.insert(NonScientificDriver::StrategicReprioritization);
        }

        if !safety_efficacy_negated && SCIENTIFIC_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
            scientific_failure_hit = true;
        }

        if [
            "merger",
            "acquisition",
            "m&a",
            "portfolio overlap",
            "pipeline overlap",
            "post-merger",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            drivers.insert(NonScientificDriver::MergerPortfolioOverlap);
        }

        if [
            "therapeutic area exit",
            "ta exit",
            "exited neuroscience",
            "exited oncology",
            "exited immunology",
            "exited cardiovascular",
            "divested franchise",
            "discontinued franchise",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            drivers.insert(NonScientificDriver::TherapeuticAreaExit);
        }

        if [
            "ftc",
            "antitrust",
            "divestiture",
            "consent decree",
            "competition authority",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            drivers.insert(NonScientificDriver::FtcDivestiture);
        }

        if [
            "commercial",
            "market size",
            "peak sales",
            "patent life",
            "patent expiry",
            "loss of exclusivity",
            "blockbuster threshold",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            drivers.insert(NonScientificDriver::CommercialSizingOrPatentLife);
        }

        if [
            "strategic reprioritization",
            "portfolio prioritization",
            "pipeline reprioritization",
            "business decision",
            "strategic reasons",
            "resource allocation",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
        {
            drivers.insert(NonScientificDriver::StrategicReprioritization);
        }
    }

    if scientific_failure_hit {
        (ShelvingReason::ScientificFailure, Vec::new())
    } else if !drivers.is_empty() {
        (
            ShelvingReason::NonScientificShelving,
            drivers.into_iter().collect(),
        )
    } else {
        (ShelvingReason::Unknown, Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::DrugModality;
    use crate::domain::shockwave_arbitrage::{
        DeliveryPkProfile, PatentTransferHop, PriorClinicalTrialRecord,
    };

    #[test]
    fn off_target_safety_blowup_flags_sympathy_crash_and_read_through_risk() {
        let input = ShockwaveEventInput {
            event_ticker: "BLOW".into(),
            event_program: "BLW-101".into(),
            target: "TYK2".into(),
            pathway: "JAK-STAT".into(),
            indication: "Plaque Psoriasis".into(),
            outcome: ReadoutOutcome::OffTargetSafetyBlowup,
            event_modality: DrugModality::SmallMolecule,
            event_delivery_pk: DeliveryPkProfile::OralSystemic,
            event_selectivity_ratio: Some(dec!(3)),
            failure_mechanism_notes: Some("JAK1/2 off-target hematologic toxicity".into()),
            peers: vec![
                ShockwavePeerInput {
                    ticker: "CLEAN".into(),
                    company_name: "CleanSelect Bio".into(),
                    program_name: "CLN-200".into(),
                    target: "TYK2".into(),
                    pathway: "JAK-STAT".into(),
                    indication: "Plaque Psoriasis".into(),
                    modality: DrugModality::SmallMolecule,
                    delivery_pk: DeliveryPkProfile::OralSystemic,
                    target_overlap: TargetPathwayOverlap::SameTargetDistinctBinding,
                    stock_drawdown_pct: dec!(-24.0),
                    selectivity_ratio: Some(dec!(120)),
                    differentiation_notes: vec!["Allosteric JH2 binder >100x selective".into()],
                },
                ShockwavePeerInput {
                    ticker: "METOO".into(),
                    company_name: "MeToo Kinase".into(),
                    program_name: "MTK-10".into(),
                    target: "TYK2".into(),
                    pathway: "JAK-STAT".into(),
                    indication: "Plaque Psoriasis".into(),
                    modality: DrugModality::SmallMolecule,
                    delivery_pk: DeliveryPkProfile::OralSystemic,
                    target_overlap: TargetPathwayOverlap::ExactTarget,
                    stock_drawdown_pct: dec!(-18.0),
                    selectivity_ratio: Some(dec!(4)),
                    differentiation_notes: vec![],
                },
            ],
        };

        let report = scan_readout_shockwave(&input);
        assert_eq!(report.sympathy_crash_count, 1);
        assert_eq!(report.read_through_risk_count, 1);
        assert_eq!(report.top_alpha_opportunity.as_deref(), Some("CLEAN"));

        let clean = report
            .assessments
            .iter()
            .find(|a| a.ticker == "CLEAN")
            .unwrap();
        assert_eq!(
            clean.classification,
            ShockwavePeerClassification::SympathyCrashOpportunity
        );
        assert!(clean.selectivity_mismatch_score >= dec!(50));
        assert!(clean.shockwave_alpha_score >= dec!(55));
        assert!(!clean.mechanistic_rationale.is_empty());

        let metoo = report
            .assessments
            .iter()
            .find(|a| a.ticker == "METOO")
            .unwrap();
        assert_eq!(
            metoo.classification,
            ShockwavePeerClassification::ReadThroughRisk
        );
        assert_eq!(metoo.shockwave_alpha_score, Decimal::ZERO);
    }

    #[test]
    fn positive_efficacy_creates_validation_tailwind_for_differentiated_peer() {
        let input = ShockwaveEventInput {
            event_ticker: "LEAD".into(),
            event_program: "LD-1".into(),
            target: "TL1A".into(),
            pathway: "TNFSF15-DR3".into(),
            indication: "Ulcerative Colitis".into(),
            outcome: ReadoutOutcome::PositiveEfficacy,
            event_modality: DrugModality::Antibody,
            event_delivery_pk: DeliveryPkProfile::IvSystemic,
            event_selectivity_ratio: None,
            failure_mechanism_notes: None,
            peers: vec![
                ShockwavePeerInput {
                    ticker: "SUBQ".into(),
                    company_name: "SubQ Bio".into(),
                    program_name: "SQ-TL1A".into(),
                    target: "TL1A".into(),
                    pathway: "TNFSF15-DR3".into(),
                    indication: "Ulcerative Colitis".into(),
                    modality: DrugModality::Antibody,
                    delivery_pk: DeliveryPkProfile::SubcutaneousDepot,
                    target_overlap: TargetPathwayOverlap::SameTargetDistinctBinding,
                    stock_drawdown_pct: dec!(2.5),
                    selectivity_ratio: None,
                    differentiation_notes: vec!["Q8W subcutaneous half-life extended".into()],
                },
                ShockwavePeerInput {
                    ticker: "UNREL".into(),
                    company_name: "Unrelated IBD".into(),
                    program_name: "U-9".into(),
                    target: "S1PR1".into(),
                    pathway: "Sphingosine".into(),
                    indication: "Ulcerative Colitis".into(),
                    modality: DrugModality::SmallMolecule,
                    delivery_pk: DeliveryPkProfile::OralSystemic,
                    target_overlap: TargetPathwayOverlap::RelatedIndicationDistinctTarget,
                    stock_drawdown_pct: dec!(1.0),
                    selectivity_ratio: None,
                    differentiation_notes: vec![],
                },
            ],
        };

        let report = scan_readout_shockwave(&input);
        assert_eq!(report.validation_tailwind_count, 1);
        assert_eq!(report.neutral_peer_count, 1);
        assert_eq!(report.top_alpha_opportunity.as_deref(), Some("SUBQ"));

        let subq = &report.assessments[0];
        assert_eq!(subq.ticker, "SUBQ");
        assert_eq!(
            subq.classification,
            ShockwavePeerClassification::ValidationTailwind
        );
        assert!(subq.shockwave_alpha_score >= dec!(65));
    }

    #[test]
    fn on_target_safety_blowup_penalizes_systemic_exact_peer_but_spares_gut_restricted() {
        let input = ShockwaveEventInput {
            event_ticker: "SYST".into(),
            event_program: "SYS-9".into(),
            target: "Pan-JAK".into(),
            pathway: "JAK-STAT".into(),
            indication: "Ulcerative Colitis".into(),
            outcome: ReadoutOutcome::OnTargetSafetyBlowup,
            event_modality: DrugModality::SmallMolecule,
            event_delivery_pk: DeliveryPkProfile::OralSystemic,
            event_selectivity_ratio: None,
            failure_mechanism_notes: Some("On-target systemic MACE / thrombosis".into()),
            peers: vec![
                ShockwavePeerInput {
                    ticker: "GUTX".into(),
                    company_name: "GutLocal Bio".into(),
                    program_name: "GUT-1".into(),
                    target: "Pan-JAK".into(),
                    pathway: "JAK-STAT".into(),
                    indication: "Ulcerative Colitis".into(),
                    modality: DrugModality::SmallMolecule,
                    delivery_pk: DeliveryPkProfile::OralGutRestricted,
                    target_overlap: TargetPathwayOverlap::ExactTarget,
                    stock_drawdown_pct: dec!(-19.5),
                    selectivity_ratio: None,
                    differentiation_notes: vec!["<1% systemic bioavailability".into()],
                },
                ShockwavePeerInput {
                    ticker: "SYST2".into(),
                    company_name: "Systemic Peer".into(),
                    program_name: "SYS-2".into(),
                    target: "Pan-JAK".into(),
                    pathway: "JAK-STAT".into(),
                    indication: "Ulcerative Colitis".into(),
                    modality: DrugModality::SmallMolecule,
                    delivery_pk: DeliveryPkProfile::OralSystemic,
                    target_overlap: TargetPathwayOverlap::ExactTarget,
                    stock_drawdown_pct: dec!(-20.0),
                    selectivity_ratio: None,
                    differentiation_notes: vec![],
                },
            ],
        };

        let report = scan_readout_shockwave(&input);
        let gutx = report
            .assessments
            .iter()
            .find(|a| a.ticker == "GUTX")
            .unwrap();
        let syst2 = report
            .assessments
            .iter()
            .find(|a| a.ticker == "SYST2")
            .unwrap();
        assert_eq!(
            gutx.classification,
            ShockwavePeerClassification::SympathyCrashOpportunity
        );
        assert_eq!(
            syst2.classification,
            ShockwavePeerClassification::ReadThroughRisk
        );
    }

    #[test]
    fn shelf_arbitrage_rewards_non_scientific_phase2_big_pharma_origin() {
        let input = ShelfProvenanceInput {
            current_ticker: "NEWT".into(),
            current_sponsor: "NewCo Therapeutics".into(),
            program_name: "NWT-401".into(),
            inchikey: Some("XLYOFNOQVPJJNP-UHFFFAOYSA-N".into()),
            synonyms: vec!["NWT-401".into(), "PF-06821497".into()],
            prior_trials: vec![PriorClinicalTrialRecord {
                nct_id: "NCT03460977".into(),
                lead_sponsor: "Pfizer".into(),
                collaborators: vec![],
                other_names: vec!["PF-06821497".into()],
                max_phase: ProgramStage::Phase2,
                overall_status: "TERMINATED".into(),
                why_stopped: Some(
                    "Strategic reprioritization following merger portfolio overlap; not due to safety or efficacy."
                        .into(),
                ),
            }],
            patent_transfers: vec![PatentTransferHop {
                patent_or_application_id: "US10858342B2".into(),
                assignor: "PFIZER INC.".into(),
                assignee: "NEWCO THERAPEUTICS INC.".into(),
                recorded_date: Some("2024-06-15".into()),
                conveyance_text: "ASSIGNMENT OF ASSIGNORS INTEREST".into(),
            }],
            current_stage: ProgramStage::Phase2,
            highest_derisked_phase_at_shelving: None,
            shelving_notes: vec!["FTC divestiture / portfolio overlap post-merger".into()],
            is_focused_biotech_acquirer: true,
            upfront_deal_value_usd_m: Some(dec!(15)),
        };

        let report = evaluate_shelf_arbitrage(&input);
        assert!(report.big_pharma_origin_detected);
        assert_eq!(report.ancestral_big_pharma, vec!["Pfizer".to_string()]);
        assert_eq!(
            report.shelving_reason,
            ShelvingReason::NonScientificShelving
        );
        assert!(
            report
                .non_scientific_drivers
                .contains(&NonScientificDriver::MergerPortfolioOverlap)
        );
        assert!(
            report
                .non_scientific_drivers
                .contains(&NonScientificDriver::FtcDivestiture)
        );
        assert_eq!(report.highest_derisked_phase, ProgramStage::Phase2);
        assert!(report.shelf_arbitrage_score >= dec!(90));
        assert!(report.matched_evidence.len() >= 4);
    }

    #[test]
    fn shelf_arbitrage_penalizes_scientific_failure_even_with_big_pharma_origin() {
        let input = ShelfProvenanceInput {
            current_ticker: "ZOMB".into(),
            current_sponsor: "Zombie Bio".into(),
            program_name: "ZMB-1".into(),
            inchikey: None,
            synonyms: vec!["AZD9999".into()],
            prior_trials: vec![PriorClinicalTrialRecord {
                nct_id: "NCT04000001".into(),
                lead_sponsor: "AstraZeneca".into(),
                collaborators: vec![],
                other_names: vec!["AZD9999".into()],
                max_phase: ProgramStage::Phase2,
                overall_status: "TERMINATED".into(),
                why_stopped: Some(
                    "Terminated for futility; failed to meet primary endpoint.".into(),
                ),
            }],
            patent_transfers: vec![],
            current_stage: ProgramStage::Phase2,
            highest_derisked_phase_at_shelving: Some(ProgramStage::Phase2),
            shelving_notes: vec![],
            is_focused_biotech_acquirer: true,
            upfront_deal_value_usd_m: None,
        };

        let report = evaluate_shelf_arbitrage(&input);
        assert!(report.big_pharma_origin_detected);
        assert_eq!(report.ancestral_big_pharma, vec!["AstraZeneca".to_string()]);
        assert_eq!(report.shelving_reason, ShelvingReason::ScientificFailure);
        assert!(report.shelf_arbitrage_score <= dec!(15));
    }

    #[test]
    fn big_pharma_code_matcher_avoids_false_positives_on_regular_words() {
        assert_eq!(match_big_pharma_code_prefix("PF-06821497"), Some("Pfizer"));
        assert_eq!(match_big_pharma_code_prefix("LY3502970"), Some("Eli Lilly"));
        assert_eq!(match_big_pharma_code_prefix("RO7198457"), Some("Roche"));
        assert_eq!(match_big_pharma_code_prefix("NVP-BKM120"), Some("Novartis"));
        assert_eq!(
            match_big_pharma_code_prefix("BI 765423"),
            Some("Boehringer Ingelheim")
        );
        assert_eq!(match_big_pharma_code_prefix("BAY 2927088"), Some("Bayer"));
        assert_eq!(match_big_pharma_code_prefix("Lysine"), None);
        assert_eq!(match_big_pharma_code_prefix("Rosuvastatin"), None);
        assert_eq!(match_big_pharma_sponsor("Limbs Bio"), None);
        assert_eq!(
            match_big_pharma_sponsor("Bristol-Myers Squibb"),
            Some("BMS")
        );
        assert_eq!(
            match_big_pharma_sponsor("Janssen Research & Development"),
            Some("J&J / Janssen")
        );
    }

    #[test]
    fn pk_formulation_failure_flags_distinct_delivery_sympathy_crash_and_same_pk_risk() {
        let input = ShockwaveEventInput {
            event_ticker: "POORPK".into(),
            event_program: "PPK-1".into(),
            target: "LRRK2".into(),
            pathway: "Autophagy".into(),
            indication: "Parkinson's Disease".into(),
            outcome: ReadoutOutcome::PkFormulationFailure,
            event_modality: DrugModality::SmallMolecule,
            event_delivery_pk: DeliveryPkProfile::OralSystemic,
            event_selectivity_ratio: None,
            failure_mechanism_notes: Some("Insufficient CSF trough exposure".into()),
            peers: vec![
                ShockwavePeerInput {
                    ticker: "BRAIN".into(),
                    company_name: "BrainPenetrant Bio".into(),
                    program_name: "BP-2".into(),
                    target: "LRRK2".into(),
                    pathway: "Autophagy".into(),
                    indication: "Parkinson's Disease".into(),
                    modality: DrugModality::SmallMolecule,
                    delivery_pk: DeliveryPkProfile::OralCnsPenetrant,
                    target_overlap: TargetPathwayOverlap::ExactTarget,
                    stock_drawdown_pct: dec!(-16.0),
                    selectivity_ratio: None,
                    differentiation_notes: vec!["Kp,uu > 0.8".into()],
                },
                ShockwavePeerInput {
                    ticker: "SAMEPK".into(),
                    company_name: "SamePK Bio".into(),
                    program_name: "SPK-1".into(),
                    target: "LRRK2".into(),
                    pathway: "Autophagy".into(),
                    indication: "Parkinson's Disease".into(),
                    modality: DrugModality::SmallMolecule,
                    delivery_pk: DeliveryPkProfile::OralSystemic,
                    target_overlap: TargetPathwayOverlap::ExactTarget,
                    stock_drawdown_pct: dec!(-14.0),
                    selectivity_ratio: None,
                    differentiation_notes: vec![],
                },
            ],
        };

        let report = scan_readout_shockwave(&input);
        let brain = report
            .assessments
            .iter()
            .find(|a| a.ticker == "BRAIN")
            .unwrap();
        let samepk = report
            .assessments
            .iter()
            .find(|a| a.ticker == "SAMEPK")
            .unwrap();
        assert_eq!(
            brain.classification,
            ShockwavePeerClassification::SympathyCrashOpportunity
        );
        assert_eq!(
            samepk.classification,
            ShockwavePeerClassification::ReadThroughRisk
        );
    }

    #[test]
    fn efficacy_failure_flags_exact_target_risk_and_spares_distinct_target_sympathy_crash() {
        let input = ShockwaveEventInput {
            event_ticker: "MISS".into(),
            event_program: "MS-1".into(),
            target: "TIGIT".into(),
            pathway: "Checkpoint".into(),
            indication: "NSCLC".into(),
            outcome: ReadoutOutcome::EfficacyFailure,
            event_modality: DrugModality::Antibody,
            event_delivery_pk: DeliveryPkProfile::IvSystemic,
            event_selectivity_ratio: None,
            failure_mechanism_notes: None,
            peers: vec![
                ShockwavePeerInput {
                    ticker: "CLONE".into(),
                    company_name: "CloneTigit".into(),
                    program_name: "CT-1".into(),
                    target: "TIGIT".into(),
                    pathway: "Checkpoint".into(),
                    indication: "NSCLC".into(),
                    modality: DrugModality::Antibody,
                    delivery_pk: DeliveryPkProfile::IvSystemic,
                    target_overlap: TargetPathwayOverlap::ExactTarget,
                    stock_drawdown_pct: dec!(-30.0),
                    selectivity_ratio: None,
                    differentiation_notes: vec![],
                },
                ShockwavePeerInput {
                    ticker: "DIFF".into(),
                    company_name: "DistinctADC".into(),
                    program_name: "DA-7".into(),
                    target: "TROP2".into(),
                    pathway: "Cytotoxic".into(),
                    indication: "NSCLC".into(),
                    modality: DrugModality::Adc,
                    delivery_pk: DeliveryPkProfile::TargetedAdcConjugate,
                    target_overlap: TargetPathwayOverlap::RelatedIndicationDistinctTarget,
                    stock_drawdown_pct: dec!(-12.0),
                    selectivity_ratio: None,
                    differentiation_notes: vec![],
                },
            ],
        };

        let report = scan_readout_shockwave(&input);
        assert_eq!(report.read_through_risk_count, 1);
        assert_eq!(report.sympathy_crash_count, 1);
        assert_eq!(report.top_alpha_opportunity.as_deref(), Some("DIFF"));
    }

    #[test]
    fn all_seventeen_seeded_big_pharma_sponsors_match_and_unknown_shelving_scores_moderately() {
        let samples = [
            ("Pfizer Inc.", "Pfizer"),
            ("F. Hoffmann-La Roche", "Roche"),
            ("Novartis Pharmaceuticals", "Novartis"),
            ("Bristol-Myers Squibb", "BMS"),
            ("Merck Sharp & Dohme", "Merck"),
            ("AstraZeneca AB", "AstraZeneca"),
            ("Sanofi-Aventis", "Sanofi"),
            ("GlaxoSmithKline", "GSK"),
            ("Eli Lilly and Company", "Eli Lilly"),
            ("AbbVie Inc.", "AbbVie"),
            ("Janssen Biotech", "J&J / Janssen"),
            ("Amgen Inc.", "Amgen"),
            ("Takeda Pharmaceutical", "Takeda"),
            ("Biogen Idec", "Biogen"),
            ("Gilead Sciences", "Gilead"),
            ("Boehringer Ingelheim", "Boehringer Ingelheim"),
            ("Bayer AG", "Bayer"),
        ];
        for (raw, expected) in samples {
            assert_eq!(
                match_big_pharma_sponsor(raw),
                Some(expected),
                "failed on {raw}"
            );
        }

        let unknown_input = ShelfProvenanceInput {
            current_ticker: "UNKN".into(),
            current_sponsor: "Focused Bio".into(),
            program_name: "UK-1".into(),
            inchikey: None,
            synonyms: vec!["GSK2857916".into()],
            prior_trials: vec![],
            patent_transfers: vec![],
            current_stage: ProgramStage::Phase1_2,
            highest_derisked_phase_at_shelving: Some(ProgramStage::Phase1_2),
            shelving_notes: vec![],
            is_focused_biotech_acquirer: true,
            upfront_deal_value_usd_m: None,
        };
        let report = evaluate_shelf_arbitrage(&unknown_input);
        assert!(report.big_pharma_origin_detected);
        assert_eq!(report.shelving_reason, ShelvingReason::Unknown);
        assert!(report.shelf_arbitrage_score > dec!(40) && report.shelf_arbitrage_score < dec!(80));
    }

    #[test]
    fn contains_phrase_boundary_handles_empty_and_utf8() {
        assert!(!contains_phrase_boundary("pfizer inc", ""));
        assert!(!contains_phrase_boundary("aébc", "é"));
        assert!(contains_phrase_boundary("αβ café γδ", "café"));
        assert!(!contains_phrase_boundary("αβcaféx", "café"));
    }
}
