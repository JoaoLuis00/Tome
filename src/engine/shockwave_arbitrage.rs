//! Event-Driven Shockwave Hunter and Big Pharma Shelf-Arbitrage Provenance Auditor.

use std::collections::BTreeSet;

use rust_decimal::{Decimal, dec};

use crate::domain::research::ProgramStage::*;
use crate::domain::shockwave_arbitrage::{
    NonScientificDriver::{self, *},
    ProvenanceEvidence,
    ProvenanceSignalSource::*,
    ReadoutOutcome::*,
    ShelfArbitrageReport, ShelfProvenanceInput, ShelvingReason, ShockwaveEventInput,
    ShockwavePeerAssessment,
    ShockwavePeerClassification::*,
    ShockwavePeerInput, ShockwaveScanReport,
    TargetPathwayOverlap::*,
};
use crate::engine::math::{clamp_score, has_pipe, pick};

const BIG_PHARMA: &[(&str, &str, &str)] = &[
    (
        "Pfizer",
        "pfizer|wyeth|seagen|hospira|arena pharmaceuticals",
        "PF-|PF |CP-",
    ),
    ("Roche", "roche|hoffmann-la roche|genentech|chugai", "RO|RG"),
    (
        "Novartis",
        "novartis|sandoz|ciba-geigy",
        "NVP-|NVP |LJM|LOU|CFZ",
    ),
    (
        "BMS",
        "bristol-myers squibb|bristol myers squibb|bms|celgene|mirati",
        "BMS-|BMS |CC-",
    ),
    (
        "Merck",
        "merck & co|merck sharp & dohme|merck sharp and dohme|msd|schering-plough|merck",
        "MK-|MK |SCH-",
    ),
    (
        "AstraZeneca",
        "astrazeneca|astra zeneca|medimmune|alexion",
        "AZD|MEDI",
    ),
    ("Sanofi", "sanofi|sanofi-aventis|genzyme", "SAR|GZ"),
    (
        "GSK",
        "glaxosmithkline|glaxo smith kline|gsk|glaxo wellcome|smithkline beecham",
        "GSK|GW|SB-",
    ),
    ("Eli Lilly", "eli lilly|lilly|loxo oncology", "LY"),
    (
        "AbbVie",
        "abbvie|abbott laboratories|allergan|pharmacyclics",
        "ABBV-|ABBV |ABT-",
    ),
    (
        "J&J / Janssen",
        "johnson & johnson|johnson and johnson|janssen|j&j|actelion|centocor",
        "JNJ-|JNJ ",
    ),
    (
        "Amgen",
        "amgen|horizon therapeutics|immunex",
        "AMG|AMG-|AMG ",
    ),
    (
        "Takeda",
        "takeda|shire|millennium pharmaceuticals",
        "TAK-|TAK |MLN",
    ),
    ("Biogen", "biogen|biogen idec", "BIIB"),
    ("Gilead", "gilead|kite pharma|immunomedics", "GS-|GS "),
    (
        "Boehringer Ingelheim",
        "boehringer ingelheim|boehringer",
        "BI-|BI ",
    ),
    ("Bayer", "bayer|bayer healthcare|bayer ag", "BAY-|BAY "),
];

pub fn match_big_pharma_sponsor(name: &str) -> Option<&'static str> {
    let norm = name.trim().to_ascii_lowercase();
    (!norm.is_empty())
        .then(|| {
            BIG_PHARMA
                .iter()
                .find(|(_, als, _)| als.split('|').any(|a| contains_phrase_boundary(&norm, a)))
                .map(|e| e.0)
        })
        .flatten()
}

pub fn match_big_pharma_code_prefix(synonym: &str) -> Option<&'static str> {
    let up = synonym.trim().to_ascii_uppercase();
    if up.len() < 4 {
        return None;
    }
    BIG_PHARMA
        .iter()
        .find(|(_, _, pfs)| {
            pfs.split('|').any(|p| {
                up.strip_prefix(p).is_some_and(|r| {
                    let r = r.trim_start_matches(['-', ' ']);
                    r.bytes().take_while(u8::is_ascii_digit).count() >= 2
                        || ((p == "NVP-" || p == "NVP ")
                            && r.len() >= 5
                            && r.bytes().filter(u8::is_ascii_digit).count() >= 3)
                })
            })
        })
        .map(|e| e.0)
}

fn contains_phrase_boundary(hay: &str, ndl: &str) -> bool {
    if ndl.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = hay[start..].find(ndl) {
        let (s, e) = (start + pos, start + pos + ndl.len());
        let ok_l = s == 0
            || !hay[..s]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        let ok_r = e == hay.len()
            || !hay[e..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if ok_l && ok_r {
            return true;
        }
        start = s + hay[s..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

pub fn scan_readout_shockwave(input: &ShockwaveEventInput) -> ShockwaveScanReport {
    let mut ass: Vec<_> = input.peers.iter().map(|p| assess_peer(input, p)).collect();
    ass.sort_by(|a, b| {
        b.shockwave_alpha_score
            .cmp(&a.shockwave_alpha_score)
            .then_with(|| {
                b.selectivity_mismatch_score
                    .cmp(&a.selectivity_mismatch_score)
            })
            .then_with(|| a.ticker.cmp(&b.ticker))
    });
    let cnt = |c| ass.iter().filter(|a| a.classification == c).count();
    let top = ass
        .iter()
        .find(|a| {
            matches!(
                a.classification,
                SympathyCrashOpportunity | ValidationTailwind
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
        sympathy_crash_count: cnt(SympathyCrashOpportunity),
        validation_tailwind_count: cnt(ValidationTailwind),
        read_through_risk_count: cnt(ReadThroughRisk),
        neutral_peer_count: cnt(NeutralPeer),
        top_alpha_opportunity: top,
        assessments: ass,
    }
}

fn assess_peer(ev: &ShockwaveEventInput, peer: &ShockwavePeerInput) -> ShockwavePeerAssessment {
    let mut rat = Vec::new();
    let mm = compute_selectivity_mismatch(ev, peer, &mut rat);
    let (sold, md, pkd) = (
        peer.stock_drawdown_pct <= dec!(-5),
        peer.modality != ev.event_modality,
        peer.delivery_pk != ev.event_delivery_pk,
    );
    let (dd, ep, tgt, pth) = (
        peer.stock_drawdown_pct,
        &ev.event_program,
        &ev.target,
        &ev.pathway,
    );
    let (ptk, pnm, pl, pm) = (
        &peer.ticker,
        &peer.program_name,
        peer.delivery_pk.label(),
        peer.modality.label(),
    );

    let (cls, msg) = match ev.outcome {
        PositiveEfficacy => match peer.target_overlap {
            ExactTarget | SameTargetDistinctBinding => (ValidationTailwind, format!("Positive readout on {tgt} de-risks target biology for {pnm} ({ptk}).")),
            SamePathwayUpstreamDownstream => (ValidationTailwind, format!("Positive readout validates the {pth} pathway; peer targets an adjacent pathway node.")),
            RelatedIndicationDistinctTarget => (NeutralPeer, "Distinct molecular target in same indication; limited direct mechanistic read-through.".into()),
        },
        OffTargetSafetyBlowup => if mm >= dec!(40) && sold {
            (SympathyCrashOpportunity, format!("Sympathy selloff ({dd:.1}%) despite strong selectivity/modality insulation (mismatch score {mm:.1}/100) from {ep}'s off-target toxicity."))
        } else if mm < dec!(25) && peer.target_overlap == ExactTarget && !md {
            (ReadThroughRisk, "Shares exact target, modality, and low selectivity differentiation — elevated off-target class read-through risk.".into())
        } else { (NeutralPeer, "No actionable sympathy dislocation or direct off-target class liability.".into()) },
        PkFormulationFailure => if (pkd || md || mm >= dec!(35)) && sold {
            (SympathyCrashOpportunity, format!("Sympathy selloff ({dd:.1}%) despite distinct delivery/PK or modality profile ({pl}, {pm}) insulating against {ep}'s PK/formulation failure."))
        } else if !pkd && !md && peer.target_overlap == ExactTarget {
            (ReadThroughRisk, "Shares exact target, modality, and delivery/PK profile with failed readout — direct PK read-through risk.".into())
        } else { (NeutralPeer, "PK/formulation failure does not create an actionable dislocation for this peer.".into()) },
        OnTargetSafetyBlowup => {
            let ti = pkd && peer.delivery_pk.is_tissue_restricted();
            if peer.target_overlap == ExactTarget && !pkd {
                (ReadThroughRisk, format!("Exact target ({tgt}) and identical systemic delivery/PK ({pl}) — directly exposed to on-target mechanism toxicity."))
            } else if peer.target_overlap == SameTargetDistinctBinding && !pkd && mm < dec!(45) {
                (ReadThroughRisk, "Same target with shared delivery/PK exposes peer to on-target safety read-through.".into())
            } else if sold && (matches!(peer.target_overlap, RelatedIndicationDistinctTarget | SamePathwayUpstreamDownstream) || ti || (pkd && mm >= dec!(45))) {
                (SympathyCrashOpportunity, format!("Blanket indication selloff ({dd:.1}%) hit peer despite pathway/tissue-restriction insulation from on-target toxicity."))
            } else { (NeutralPeer, "Partial insulation from on-target safety blowup without a sympathy crash dislocation.".into()) }
        }
        EfficacyFailure => if peer.target_overlap == ExactTarget && ((!md && !pkd) || mm < dec!(35)) {
            (ReadThroughRisk, format!("Exact target ({tgt}) efficacy miss with insufficient modality/PK differentiation — high biological read-through risk."))
        } else if mm >= dec!(45) && sold {
            (SympathyCrashOpportunity, format!("Sympathy selloff ({dd:.1}%) despite strong mechanistic/delivery differentiation (mismatch score {mm:.1}/100) from failed efficacy readout."))
        } else { (NeutralPeer, "Efficacy failure read-through is muted; no sympathy-crash dislocation detected.".into()) },
    };
    rat.push(msg);

    let alpha = match cls {
        SympathyCrashOpportunity => {
            clamp_score(mm * dec!(0.55) + (-dd).clamp(Decimal::ZERO, dec!(40)) * dec!(1.125))
        }
        ValidationTailwind => {
            let base = match peer.target_overlap {
                ExactTarget | SameTargetDistinctBinding => dec!(45),
                SamePathwayUpstreamDownstream => dec!(32),
                RelatedIndicationDistinctTarget => dec!(15),
            };
            let mkt = if dd <= dec!(5) {
                dec!(10)
            } else {
                pick(dd >= dec!(25), dec!(-10), Decimal::ZERO)
            };
            clamp_score(base + mm * dec!(0.45) + mkt)
        }
        ReadThroughRisk => Decimal::ZERO,
        NeutralPeer => clamp_score((mm * dec!(0.20)).min(dec!(25))),
    };
    ShockwavePeerAssessment {
        ticker: peer.ticker.clone(),
        company_name: peer.company_name.clone(),
        program_name: peer.program_name.clone(),
        classification: cls,
        stock_drawdown_pct: dd,
        selectivity_mismatch_score: mm,
        shockwave_alpha_score: alpha,
        mechanistic_rationale: rat,
    }
}

fn compute_selectivity_mismatch(
    ev: &ShockwaveEventInput,
    peer: &ShockwavePeerInput,
    rat: &mut Vec<String>,
) -> Decimal {
    let mut sc = Decimal::ZERO;
    match (peer.selectivity_ratio, ev.event_selectivity_ratio) {
        (Some(ps), Some(es)) if es > Decimal::ZERO => {
            let fold = ps / es;
            let pts = if fold >= dec!(20) {
                dec!(45)
            } else if fold >= dec!(10) {
                dec!(35)
            } else if fold >= dec!(5) {
                dec!(25)
            } else {
                pick(fold >= dec!(2), dec!(12), Decimal::ZERO)
            };
            if pts > Decimal::ZERO {
                rat.push(format!("Selectivity advantage: {ps:.1}x vs readout drug's {es:.1}x ({fold:.1}-fold cleaner selectivity profile)."));
            }
            sc += pts;
        }
        (Some(ps), None) => {
            let pts = if ps >= dec!(100) {
                dec!(40)
            } else if ps >= dec!(30) {
                dec!(30)
            } else {
                pick(ps >= dec!(10), dec!(18), Decimal::ZERO)
            };
            if pts > Decimal::ZERO {
                rat.push(format!(
                    "High absolute selectivity ratio ({ps:.1}x) reduces off-target liability."
                ));
            }
            sc += pts;
        }
        _ => {}
    }
    if peer.modality != ev.event_modality {
        let (pm, em) = (peer.modality.label(), ev.event_modality.label());
        sc += dec!(25);
        rat.push(format!("Distinct modality: {pm} vs readout drug's {em}."));
    }
    if peer.delivery_pk != ev.event_delivery_pk {
        let (pl, el) = (peer.delivery_pk.label(), ev.event_delivery_pk.label());
        sc += pick(peer.delivery_pk.is_tissue_restricted(), dec!(25), dec!(20));
        rat.push(format!(
            "Distinct delivery/PK profile: {pl} vs readout drug's {el}."
        ));
    }
    let (pt, et, ei, ep) = (&peer.target, &ev.target, &ev.indication, &ev.pathway);
    match peer.target_overlap {
        RelatedIndicationDistinctTarget => {
            sc += dec!(25);
            rat.push(format!(
                "Distinct molecular target ({pt} vs {et}) within {ei}."
            ));
        }
        SamePathwayUpstreamDownstream => {
            sc += dec!(15);
            rat.push(format!("Different node ({pt}) along the {ep} pathway."));
        }
        SameTargetDistinctBinding => {
            sc += dec!(10);
            rat.push(format!(
                "Same target ({pt}) with distinct binding mode / isoform selectivity."
            ));
        }
        ExactTarget => {}
    }
    clamp_score(sc)
}

pub fn evaluate_shelf_arbitrage(inp: &ShelfProvenanceInput) -> ShelfArbitrageReport {
    let (mut evs, mut anc, mut srcs) = (Vec::new(), BTreeSet::new(), BTreeSet::new());
    let mut rec = |src, ms: &str, can: &str, id: &str, det: String| {
        anc.insert(can.to_string());
        srcs.insert(src);
        evs.push(ProvenanceEvidence {
            source: src,
            matched_sponsor: ms.into(),
            canonical_big_pharma: can.into(),
            identifier: id.into(),
            detail: det,
        });
    };

    for syn in &inp.synonyms {
        if let Some(c) = match_big_pharma_code_prefix(syn) {
            rec(
                PubChemSynonym,
                syn,
                c,
                syn,
                format!("PubChem synonym '{syn}' matches {c} internal compound code."),
            );
        }
    }
    for tr in &inp.prior_trials {
        let (nid, ph, ls) = (&tr.nct_id, tr.max_phase.as_str(), &tr.lead_sponsor);
        if let Some(c) = match_big_pharma_sponsor(ls) {
            rec(
                ClinicalTrialsPriorSponsor,
                ls,
                c,
                nid,
                format!("Historical trial {nid} ({ph}) led by {ls} ({c})."),
            );
        }
        for col in &tr.collaborators {
            if let Some(c) = match_big_pharma_sponsor(col) {
                rec(
                    ClinicalTrialsPriorSponsor,
                    col,
                    c,
                    nid,
                    format!("Historical trial {nid} listed {col} ({c}) as collaborator."),
                );
            }
        }
        for on in &tr.other_names {
            if let Some(c) = match_big_pharma_code_prefix(on) {
                rec(
                    ClinicalTrialsOtherName,
                    on,
                    c,
                    nid,
                    format!("CT.gov otherName '{on}' in {nid} traces to {c}."),
                );
            }
        }
    }
    for hop in &inp.patent_transfers {
        let (pid, asr, ase) = (&hop.patent_or_application_id, &hop.assignor, &hop.assignee);
        if let Some(c) = match_big_pharma_sponsor(asr) {
            rec(
                UsptoPatentAssignment,
                asr,
                c,
                pid,
                format!("USPTO assignment on {pid} transferred from {asr} ({c}) to {ase}."),
            );
        }
    }
    let fp = anc.iter().next().cloned();
    if let Some(ik) = inp
        .inchikey
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        && let Some(fp) = fp
    {
        srcs.insert(PubChemInchiKey);
        evs.push(ProvenanceEvidence {
            source: PubChemInchiKey,
            matched_sponsor: fp.clone(),
            canonical_big_pharma: fp,
            identifier: ik.into(),
            detail: format!(
                "InChIKey {ik} anchors chemical identity across ancestral Big Pharma records."
            ),
        });
    }

    let bp_det = !anc.is_empty();
    let anc_bp: Vec<_> = anc.into_iter().collect();
    let corpus: Vec<_> = inp
        .shelving_notes
        .iter()
        .cloned()
        .chain(inp.prior_trials.iter().filter_map(|t| {
            t.why_stopped
                .as_ref()
                .filter(|w| !w.trim().is_empty())
                .cloned()
        }))
        .collect();
    let (reason, drivers) = classify_shelving_reason(&corpus);
    let max_ph = inp.highest_derisked_phase_at_shelving.unwrap_or_else(|| {
        inp.prior_trials
            .iter()
            .map(|t| t.max_phase)
            .max_by_key(|p| p.rank())
            .unwrap_or(inp.current_stage)
    });

    let mut rat = Vec::new();
    let score = if reason == ShelvingReason::ScientificFailure {
        rat.push("Shelved due to scientific failure (efficacy miss or unmanageable safety/toxicity) — severely penalized as a shelf-arbitrage candidate.".into());
        pick(bp_det, dec!(10), dec!(5))
    } else {
        let mut sc = Decimal::ZERO;
        if bp_det {
            sc += dec!(25) + Decimal::from((srcs.len().saturating_sub(1).min(3) * 5) as i64);
            let (ab, sl) = (anc_bp.join(", "), srcs.len());
            rat.push(format!("Confirmed ancestral Big Pharma origin ({ab}) corroborated by {sl} provenance channel(s)."));
        } else {
            rat.push("No ancestral Big Pharma provenance detected across PubChem, CT.gov, or USPTO records.".into());
        }
        match reason {
            ShelvingReason::NonScientificShelving => {
                sc += dec!(30);
                let ds = drivers
                    .iter()
                    .map(|d| d.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                rat.push(format!(
                    "Non-scientific shelving confirmed ({ds}) — biological thesis remains intact."
                ));
            }
            ShelvingReason::Unknown => {
                sc += dec!(10);
                rat.push("Shelving reason is undisclosed/unknown — verify historical Phase 1/2 readouts before underwriting.".into());
            }
            ShelvingReason::ScientificFailure => unreachable!(),
        }
        let ph_pts = match max_ph {
            Phase2 | Phase2_3 | Phase3 | Filed | Approved => dec!(20),
            Phase1_2 => dec!(17),
            Phase1 => dec!(10),
            _ => dec!(3),
        };
        sc += ph_pts;
        let ps = max_ph.as_str();
        rat.push(format!(
            "Highest de-risked stage at shelving: {ps} (+{ph_pts} pts)."
        ));
        if inp.is_focused_biotech_acquirer {
            sc += dec!(10);
            let cs = &inp.current_sponsor;
            rat.push(format!("Acquired/in-licensed by focused biotech sponsor ({cs}) with dedicated capital and execution focus."));
        }
        clamp_score(sc)
    };

    ShelfArbitrageReport {
        current_ticker: inp.current_ticker.clone(),
        current_sponsor: inp.current_sponsor.clone(),
        program_name: inp.program_name.clone(),
        big_pharma_origin_detected: bp_det,
        ancestral_big_pharma: anc_bp,
        matched_evidence: evs,
        shelving_reason: reason,
        non_scientific_drivers: drivers,
        highest_derisked_phase: max_ph,
        shelf_arbitrage_score: score,
        rationale: rat,
    }
}

fn classify_shelving_reason(corpus: &[String]) -> (ShelvingReason, Vec<NonScientificDriver>) {
    const SCI: &str = "futility|failed to meet primary|did not meet primary|missed primary|lack of efficacy|insufficient efficacy|efficacy miss|efficacy failure|on-target toxicity|unmanageable toxicity|dose-limiting toxicity|safety signal|hepatotoxicity|cardiotoxicity|clinical hold|unfavorable benefit-risk|unfavorable risk-benefit";
    const NEG: &str = "not due to safety|not related to safety|not due to efficacy|not related to efficacy|no safety or efficacy|not for safety or efficacy|not based on safety";
    const DRV: &[(&str, NonScientificDriver)] = &[
        (
            "merger|acquisition|m&a|portfolio overlap|pipeline overlap|post-merger",
            MergerPortfolioOverlap,
        ),
        (
            "therapeutic area exit|ta exit|exited neuroscience|exited oncology|exited immunology|exited cardiovascular|divested franchise|discontinued franchise",
            TherapeuticAreaExit,
        ),
        (
            "ftc|antitrust|divestiture|consent decree|competition authority",
            FtcDivestiture,
        ),
        (
            "commercial|market size|peak sales|patent life|patent expiry|loss of exclusivity|blockbuster threshold",
            CommercialSizingOrPatentLife,
        ),
        (
            "strategic reprioritization|portfolio prioritization|pipeline reprioritization|business decision|strategic reasons|resource allocation",
            StrategicReprioritization,
        ),
    ];
    let (mut sci, mut drvs) = (false, BTreeSet::new());
    for lo in corpus
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.trim().is_empty())
    {
        if has_pipe(&lo, NEG) {
            drvs.insert(StrategicReprioritization);
        } else if has_pipe(&lo, SCI) {
            sci = true;
        }
        for &(p, d) in DRV {
            if has_pipe(&lo, p) {
                drvs.insert(d);
            }
        }
    }
    if sci {
        (ShelvingReason::ScientificFailure, Vec::new())
    } else if !drvs.is_empty() {
        (
            ShelvingReason::NonScientificShelving,
            drvs.into_iter().collect(),
        )
    } else {
        (ShelvingReason::Unknown, Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::research::DrugModality::{self, *};
    use crate::domain::shockwave_arbitrage::{
        DeliveryPkProfile::{self, *},
        PatentTransferHop, PriorClinicalTrialRecord,
    };

    #[allow(clippy::too_many_arguments)]
    fn ev(
        tk: &str,
        tg: &str,
        pw: &str,
        ind: &str,
        oc: crate::domain::shockwave_arbitrage::ReadoutOutcome,
        m: DrugModality,
        pk: DeliveryPkProfile,
        peers: Vec<ShockwavePeerInput>,
    ) -> ShockwaveEventInput {
        ShockwaveEventInput {
            event_ticker: tk.into(),
            event_program: format!("{tk}-1"),
            target: tg.into(),
            pathway: pw.into(),
            indication: ind.into(),
            outcome: oc,
            event_modality: m,
            event_delivery_pk: pk,
            event_selectivity_ratio: None,
            failure_mechanism_notes: None,
            peers,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn peer(
        tk: &str,
        tg: &str,
        pw: &str,
        ind: &str,
        m: DrugModality,
        pk: DeliveryPkProfile,
        ov: crate::domain::shockwave_arbitrage::TargetPathwayOverlap,
        dd: Decimal,
    ) -> ShockwavePeerInput {
        ShockwavePeerInput {
            ticker: tk.into(),
            company_name: tk.into(),
            program_name: format!("{tk}-1"),
            target: tg.into(),
            pathway: pw.into(),
            indication: ind.into(),
            modality: m,
            delivery_pk: pk,
            target_overlap: ov,
            stock_drawdown_pct: dd,
            selectivity_ratio: None,
            differentiation_notes: Vec::new(),
        }
    }

    fn shelf(tk: &str, syn: &str) -> ShelfProvenanceInput {
        ShelfProvenanceInput {
            current_ticker: tk.into(),
            current_sponsor: "NewCo Therapeutics".into(),
            program_name: format!("{tk}-1"),
            inchikey: None,
            synonyms: vec![syn.into()],
            prior_trials: Vec::new(),
            patent_transfers: Vec::new(),
            current_stage: Phase2,
            highest_derisked_phase_at_shelving: None,
            shelving_notes: Vec::new(),
            is_focused_biotech_acquirer: true,
            upfront_deal_value_usd_m: None,
        }
    }

    fn ptr(nct: &str, sp: &str, nm: &str, why: &str) -> PriorClinicalTrialRecord {
        PriorClinicalTrialRecord {
            nct_id: nct.into(),
            lead_sponsor: sp.into(),
            collaborators: Vec::new(),
            other_names: vec![nm.into()],
            max_phase: Phase2,
            overall_status: "TERMINATED".into(),
            why_stopped: Some(why.into()),
        }
    }

    #[test]
    fn off_target_safety_blowup_flags_sympathy_crash_and_read_through_risk() {
        let p1 = ShockwavePeerInput {
            selectivity_ratio: Some(dec!(120)),
            differentiation_notes: vec!["Allosteric JH2 binder >100x selective".into()],
            ..peer(
                "CLEAN",
                "TYK2",
                "JAK-STAT",
                "Plaque Psoriasis",
                SmallMolecule,
                OralSystemic,
                SameTargetDistinctBinding,
                dec!(-24.0),
            )
        };
        let p2 = ShockwavePeerInput {
            selectivity_ratio: Some(dec!(4)),
            ..peer(
                "METOO",
                "TYK2",
                "JAK-STAT",
                "Plaque Psoriasis",
                SmallMolecule,
                OralSystemic,
                ExactTarget,
                dec!(-18.0),
            )
        };
        let inp = ShockwaveEventInput {
            event_selectivity_ratio: Some(dec!(3)),
            failure_mechanism_notes: Some("JAK1/2 off-target hematologic toxicity".into()),
            ..ev(
                "BLOW",
                "TYK2",
                "JAK-STAT",
                "Plaque Psoriasis",
                OffTargetSafetyBlowup,
                SmallMolecule,
                OralSystemic,
                vec![p1, p2],
            )
        };
        let r = scan_readout_shockwave(&inp);
        let (clean, metoo) = (
            r.assessments.iter().find(|a| a.ticker == "CLEAN").unwrap(),
            r.assessments.iter().find(|a| a.ticker == "METOO").unwrap(),
        );
        assert!(
            r.sympathy_crash_count == 1
                && r.read_through_risk_count == 1
                && r.top_alpha_opportunity.as_deref() == Some("CLEAN")
        );
        assert!(
            clean.classification == SympathyCrashOpportunity
                && clean.selectivity_mismatch_score >= dec!(50)
                && clean.shockwave_alpha_score >= dec!(55)
                && !clean.mechanistic_rationale.is_empty()
        );
        assert!(
            metoo.classification == ReadThroughRisk && metoo.shockwave_alpha_score == Decimal::ZERO
        );
    }

    #[test]
    fn positive_efficacy_creates_validation_tailwind_for_differentiated_peer() {
        let p1 = ShockwavePeerInput {
            differentiation_notes: vec!["Q8W subcutaneous half-life extended".into()],
            ..peer(
                "SUBQ",
                "TL1A",
                "TNFSF15-DR3",
                "Ulcerative Colitis",
                Antibody,
                SubcutaneousDepot,
                SameTargetDistinctBinding,
                dec!(2.5),
            )
        };
        let p2 = peer(
            "UNREL",
            "S1PR1",
            "Sphingosine",
            "Ulcerative Colitis",
            SmallMolecule,
            OralSystemic,
            RelatedIndicationDistinctTarget,
            dec!(1.0),
        );
        let r = scan_readout_shockwave(&ev(
            "LEAD",
            "TL1A",
            "TNFSF15-DR3",
            "Ulcerative Colitis",
            PositiveEfficacy,
            Antibody,
            IvSystemic,
            vec![p1, p2],
        ));
        assert!(
            r.validation_tailwind_count == 1
                && r.neutral_peer_count == 1
                && r.top_alpha_opportunity.as_deref() == Some("SUBQ")
        );
        assert!(
            r.assessments[0].ticker == "SUBQ"
                && r.assessments[0].classification == ValidationTailwind
                && r.assessments[0].shockwave_alpha_score >= dec!(65)
        );
    }

    #[test]
    fn on_target_safety_blowup_penalizes_systemic_exact_peer_but_spares_gut_restricted() {
        let p1 = ShockwavePeerInput {
            differentiation_notes: vec!["<1% systemic bioavailability".into()],
            ..peer(
                "GUTX",
                "Pan-JAK",
                "JAK-STAT",
                "Ulcerative Colitis",
                SmallMolecule,
                OralGutRestricted,
                ExactTarget,
                dec!(-19.5),
            )
        };
        let p2 = peer(
            "SYST2",
            "Pan-JAK",
            "JAK-STAT",
            "Ulcerative Colitis",
            SmallMolecule,
            OralSystemic,
            ExactTarget,
            dec!(-20.0),
        );
        let r = scan_readout_shockwave(&ShockwaveEventInput {
            failure_mechanism_notes: Some("On-target systemic MACE / thrombosis".into()),
            ..ev(
                "SYST",
                "Pan-JAK",
                "JAK-STAT",
                "Ulcerative Colitis",
                OnTargetSafetyBlowup,
                SmallMolecule,
                OralSystemic,
                vec![p1, p2],
            )
        });
        assert!(
            r.assessments
                .iter()
                .find(|a| a.ticker == "GUTX")
                .unwrap()
                .classification
                == SympathyCrashOpportunity
        );
        assert!(
            r.assessments
                .iter()
                .find(|a| a.ticker == "SYST2")
                .unwrap()
                .classification
                == ReadThroughRisk
        );
    }

    #[test]
    fn shelf_arbitrage_rewards_non_scientific_phase2_big_pharma_origin() {
        let r = evaluate_shelf_arbitrage(&ShelfProvenanceInput {
            inchikey: Some("XLYOFNOQVPJJNP-UHFFFAOYSA-N".into()),
            synonyms: vec!["NWT-401".into(), "PF-06821497".into()],
            prior_trials: vec![ptr(
                "NCT03460977",
                "Pfizer",
                "PF-06821497",
                "Strategic reprioritization following merger portfolio overlap; not due to safety or efficacy.",
            )],
            patent_transfers: vec![PatentTransferHop {
                patent_or_application_id: "US10858342B2".into(),
                assignor: "PFIZER INC.".into(),
                assignee: "NEWCO THERAPEUTICS INC.".into(),
                recorded_date: Some("2024-06-15".into()),
                conveyance_text: "ASSIGNMENT OF ASSIGNORS INTEREST".into(),
            }],
            shelving_notes: vec!["FTC divestiture / portfolio overlap post-merger".into()],
            upfront_deal_value_usd_m: Some(dec!(15)),
            ..shelf("NEWT", "NWT-401")
        });
        assert!(
            r.big_pharma_origin_detected
                && r.ancestral_big_pharma == ["Pfizer"]
                && r.shelving_reason == ShelvingReason::NonScientificShelving
        );
        assert!(
            r.non_scientific_drivers.contains(&MergerPortfolioOverlap)
                && r.non_scientific_drivers.contains(&FtcDivestiture)
                && r.highest_derisked_phase == Phase2
                && r.shelf_arbitrage_score >= dec!(90)
                && r.matched_evidence.len() >= 4
        );
    }

    #[test]
    fn shelf_arbitrage_penalizes_scientific_failure_even_with_big_pharma_origin() {
        let r = evaluate_shelf_arbitrage(&ShelfProvenanceInput {
            prior_trials: vec![ptr(
                "NCT04000001",
                "AstraZeneca",
                "AZD9999",
                "Terminated for futility; failed to meet primary endpoint.",
            )],
            highest_derisked_phase_at_shelving: Some(Phase2),
            ..shelf("ZOMB", "AZD9999")
        });
        assert!(
            r.big_pharma_origin_detected
                && r.ancestral_big_pharma == ["AstraZeneca"]
                && r.shelving_reason == ShelvingReason::ScientificFailure
                && r.shelf_arbitrage_score <= dec!(15)
        );
    }

    #[test]
    fn big_pharma_code_matcher_avoids_false_positives_on_regular_words() {
        for (c, exp) in [
            ("PF-06821497", Some("Pfizer")),
            ("LY3502970", Some("Eli Lilly")),
            ("RO7198457", Some("Roche")),
            ("NVP-BKM120", Some("Novartis")),
            ("BI 765423", Some("Boehringer Ingelheim")),
            ("BAY 2927088", Some("Bayer")),
            ("Lysine", None),
            ("Rosuvastatin", None),
        ] {
            assert_eq!(match_big_pharma_code_prefix(c), exp);
        }
        assert!(
            match_big_pharma_sponsor("Limbs Bio").is_none()
                && match_big_pharma_sponsor("Bristol-Myers Squibb") == Some("BMS")
                && match_big_pharma_sponsor("Janssen Research & Development")
                    == Some("J&J / Janssen")
        );
    }

    #[test]
    fn pk_formulation_failure_flags_distinct_delivery_sympathy_crash_and_same_pk_risk() {
        let p1 = ShockwavePeerInput {
            differentiation_notes: vec!["Kp,uu > 0.8".into()],
            ..peer(
                "BRAIN",
                "LRRK2",
                "Autophagy",
                "Parkinson's Disease",
                SmallMolecule,
                OralCnsPenetrant,
                ExactTarget,
                dec!(-16.0),
            )
        };
        let p2 = peer(
            "SAMEPK",
            "LRRK2",
            "Autophagy",
            "Parkinson's Disease",
            SmallMolecule,
            OralSystemic,
            ExactTarget,
            dec!(-14.0),
        );
        let r = scan_readout_shockwave(&ShockwaveEventInput {
            failure_mechanism_notes: Some("Insufficient CSF trough exposure".into()),
            ..ev(
                "POORPK",
                "LRRK2",
                "Autophagy",
                "Parkinson's Disease",
                PkFormulationFailure,
                SmallMolecule,
                OralSystemic,
                vec![p1, p2],
            )
        });
        assert!(
            r.assessments
                .iter()
                .find(|a| a.ticker == "BRAIN")
                .unwrap()
                .classification
                == SympathyCrashOpportunity
        );
        assert!(
            r.assessments
                .iter()
                .find(|a| a.ticker == "SAMEPK")
                .unwrap()
                .classification
                == ReadThroughRisk
        );
    }

    #[test]
    fn efficacy_failure_flags_exact_target_risk_and_spares_distinct_target_sympathy_crash() {
        let r = scan_readout_shockwave(&ev(
            "MISS",
            "TIGIT",
            "Checkpoint",
            "NSCLC",
            EfficacyFailure,
            Antibody,
            IvSystemic,
            vec![
                peer(
                    "CLONE",
                    "TIGIT",
                    "Checkpoint",
                    "NSCLC",
                    Antibody,
                    IvSystemic,
                    ExactTarget,
                    dec!(-30.0),
                ),
                peer(
                    "DIFF",
                    "TROP2",
                    "Cytotoxic",
                    "NSCLC",
                    Adc,
                    TargetedAdcConjugate,
                    RelatedIndicationDistinctTarget,
                    dec!(-12.0),
                ),
            ],
        ));
        assert!(
            r.read_through_risk_count == 1
                && r.sympathy_crash_count == 1
                && r.top_alpha_opportunity.as_deref() == Some("DIFF")
        );
    }

    #[test]
    fn all_seventeen_seeded_big_pharma_sponsors_match_and_unknown_shelving_scores_moderately() {
        for (raw, exp) in [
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
        ] {
            assert_eq!(match_big_pharma_sponsor(raw), Some(exp), "failed on {raw}");
        }
        let r = evaluate_shelf_arbitrage(&ShelfProvenanceInput {
            current_stage: Phase1_2,
            highest_derisked_phase_at_shelving: Some(Phase1_2),
            ..shelf("UNKN", "GSK2857916")
        });
        assert!(
            r.big_pharma_origin_detected
                && r.shelving_reason == ShelvingReason::Unknown
                && r.shelf_arbitrage_score > dec!(40)
                && r.shelf_arbitrage_score < dec!(80)
        );
    }

    #[test]
    fn contains_phrase_boundary_handles_empty_and_utf8() {
        assert!(
            !contains_phrase_boundary("pfizer inc", "") && !contains_phrase_boundary("aébc", "é")
        );
        assert!(
            contains_phrase_boundary("αβ café γδ", "café")
                && !contains_phrase_boundary("αβcaféx", "café")
        );
    }
}
