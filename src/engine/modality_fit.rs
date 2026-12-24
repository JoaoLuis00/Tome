use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::{Decimal, dec};

use crate::domain::clinical_evidence::TherapeuticArea as Area;
use crate::domain::modality_fit::{
    EscapeDefenseStatus as EDS, EscapeRouteCategory as ERC, KillSwitchCategory as KS,
    ModalityFitVerdict as MFV, TargetFunctionClass as TF, TargetLocalization as TL, *,
};
use crate::domain::protocol_forensics::{ForensicsSeverity::*, RiskTier as RT};
use crate::domain::research::DrugModality;
use crate::domain::safety_forensics::{ExpressionLevel as EL, NormalTissueExpression};
use crate::domain::target_biology::{GeneticDirectionality as GD, TargetActionType as TA, *};
use crate::engine::math::{has_pipe, pick};

fn is_vital(o: &str) -> bool {
    has_pipe(
        &o.trim().to_ascii_lowercase(),
        "heart|cardiac|lung|pulmonary|liver|hepatic|brain|cns|nervous system|kidney|renal|bone marrow|hematopoietic|gastrointestinal|colon|intestine|eye|cornea|retina|skin",
    )
}
fn norm_sym(raw: &str) -> String {
    raw.trim().to_ascii_uppercase()
}

#[must_use]
pub fn evaluate_genetic_directionality(gd: GD, act: TA) -> DirectionalityCheckResult {
    use DirectionalityConcordance::*;
    let mk = |c, r| DirectionalityCheckResult {
        genetic_directionality: gd,
        action_type: act,
        concordance: c,
        rationale: r,
    };
    let (al, gl, gs) = (act.label(), gd.label(), gd.as_str());
    if gd == GD::Unverified {
        return mk(
            Unverified,
            format!(
                "Human genetic directionality is unverified for {al} action; causal polarity cannot be confirmed."
            ),
        );
    }
    let ant = matches!(
        act,
        TA::Inhibitor | TA::Antagonist | TA::Degrader | TA::GeneSilencer | TA::Antibody
    );
    let ag = act == TA::Agonist;
    match (gd, ant, ag) {
        (GD::LossOfFunctionDisease, true, _) => mk(DiscordantKillSwitch, format!("Polarity mismatch: human genetics indicates loss-of-function causes disease, but program uses {al} (inhibitory/depleting) action.")),
        (GD::GainOfFunctionInhibit | GD::LossOfFunctionProtect, _, true) => mk(DiscordantKillSwitch, format!("Polarity mismatch: human genetics indicates {gl} ({gs}) supports inhibition/silencing, but program uses Agonist activation.")),
        (GD::GainOfFunctionInhibit | GD::LossOfFunctionProtect, true, _) => mk(Concordant, format!("Polarity concordant: {gl} aligns with {al} pharmacology.")),
        (GD::LossOfFunctionDisease, _, true) => mk(Concordant, "Polarity concordant: LoF disease-causing genetics supports Agonist / functional restoration.".into()),
        _ => mk(Concordant, format!("Verified genetics ({gl}) paired with {al} action (non-strict polarity class; confirm mechanistic relevance).")),
    }
}

#[must_use]
pub fn preview_phewas_on_target_tox(
    tgt: &str,
    assocs: &[PhewasAssociation],
    liabs: &[TargetSafetyLiability],
    nts: &[NormalTissueExpression],
    gc: Option<&TargetGeneticConstraint>,
) -> PhewasToxPreview {
    let sym = norm_sym(tgt);
    let (mut sigs, mut seen) = (Vec::new(), BTreeSet::new());
    let mut add = |org: String, ph: String, sv, src: String, r: String| {
        if seen.insert((org.clone(), ph.to_ascii_lowercase())) {
            sigs.push(PhewasToxSignal {
                organ_system: org,
                phenotype: ph,
                severity: sv,
                evidence_source: src,
                rationale: r,
            });
        }
    };
    for a in assocs {
        let org = pick(
            a.organ_system.trim().is_empty(),
            "systemic".into(),
            a.organ_system.trim().to_ascii_lowercase(),
        );
        let ph = a.phenotype.trim();
        let (gw, sug) = (
            a.p_value_neg_log10.is_some_and(|p| p >= dec!(7.3)),
            a.p_value_neg_log10.is_some_and(|p| p >= dec!(5.0)),
        );
        if ph.is_empty()
            || (a
                .effect_direction
                .as_deref()
                .is_some_and(|d| d.to_ascii_lowercase().contains("protect"))
                && !a.is_severe_adverse)
        {
            continue;
        }
        let sv = if a.is_severe_adverse && (gw || is_vital(&org)) {
            Critical
        } else if a.is_severe_adverse || gw {
            Warning
        } else if sug {
            Info
        } else {
            continue;
        };
        let pn = a
            .p_value_neg_log10
            .map_or_else(String::new, |p| format!(" (-log10 p = {p})"));
        let src = pick(a.source.trim().is_empty(), "phewas", a.source.trim()).into();
        let r = format!(
            "Human PheWAS links {sym} to {ph} in {org}{pn}; monitor for on-target class toxicity."
        );
        add(org, ph.into(), sv, src, r);
    }
    for l in liabs {
        let ev = l.event.trim();
        if ev.is_empty() {
            continue;
        }
        let org = l
            .tissues
            .first()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "systemic".into());
        let sv = pick(is_vital(&org), Critical, Warning);
        let r = format!("Curated target safety liability for {sym}: {ev} ({org}).");
        add(
            org,
            ev.into(),
            sv,
            l.datasource
                .clone()
                .unwrap_or_else(|| "open_targets_safety".into()),
            r,
        );
    }
    for nt in nts.iter().filter(|n| {
        is_vital(&n.organ)
            && (n.protein_level == Some(EL::High) || n.rna_tpm.is_some_and(|t| t >= dec!(50)))
    }) {
        let tm = nt.tissue_name.trim();
        let (org, ph) = (
            nt.organ.trim().to_ascii_lowercase(),
            format!("High normal {tm} expression"),
        );
        let tn = nt
            .rna_tpm
            .map_or_else(String::new, |t| format!(" (RNA {t} TPM)"));
        let r = format!(
            "Elevated baseline {sym} expression in vital organ {tm}{tn} creates on-target toxicity liability."
        );
        add(org, ph, Warning, nt.source.clone(), r);
    }
    let hcw = gc.is_some_and(|g| {
        g.pli.is_some_and(|p| p >= dec!(0.90)) || g.loeuf.is_some_and(|l| l <= dec!(0.35))
    });
    sigs.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.organ_system.cmp(&b.organ_system))
            .then_with(|| a.phenotype.cmp(&b.phenotype))
    });
    let (cr, wr) = (
        sigs.iter().filter(|s| s.severity == Critical).count(),
        sigs.iter().filter(|s| s.severity == Warning).count(),
    );
    let tier = if cr > 0 || wr >= 3 {
        RT::High
    } else {
        pick(wr > 0 || hcw, RT::Moderate, RT::Low)
    };
    let sum = if sigs.is_empty() && !hcw {
        format!(
            "No adverse PheWAS, safety liability, or vital-organ expression signals detected for {sym}."
        )
    } else {
        let cn = pick(
            hcw,
            " High gnomAD LoF constraint (pLI >= 0.90 or LOEUF <= 0.35) noted.",
            "",
        );
        format!(
            "{sym} on-target toxicity preview ({tier} risk): {cr} critical, {wr} warning signal(s).{cn}"
        )
    };
    PhewasToxPreview {
        risk_tier: tier,
        signals: sigs,
        high_constraint_warning: hcw,
        summary: sum,
    }
}

fn kf(
    fl: &mut Vec<ModalityKillSwitchFlag>,
    c: KS,
    (s, ks): (crate::domain::protocol_forensics::ForensicsSeverity, bool),
    t: impl Into<String>,
    d: impl Into<String>,
) {
    fl.push(ModalityKillSwitchFlag {
        category: c,
        severity: s,
        is_kill_switch: ks,
        title: t.into(),
        detail: d.into(),
    });
}

#[must_use]
pub fn evaluate_modality_fit(inp: &ModalityFitInput) -> ModalityFitAssessment {
    let sym = norm_sym(&inp.target_symbol);
    let mut flags = Vec::new();
    let dc = evaluate_genetic_directionality(inp.genetic_directionality, inp.action_type);
    if dc.concordance == DirectionalityConcordance::DiscordantKillSwitch {
        kf(
            &mut flags,
            KS::GeneticDirectionalityMismatch,
            (Critical, true),
            "Genetic directionality polarity mismatch",
            dc.rationale.clone(),
        );
    }
    let px = preview_phewas_on_target_tox(
        &sym,
        &inp.phewas_associations,
        &inp.safety_liabilities,
        &inp.expression.normal_tissues,
        inp.genetic_constraint.as_ref(),
    );
    for sig in px.signals.iter().filter(|s| s.severity == Critical) {
        kf(
            &mut flags,
            KS::HumanGeneticsSafetyLiability,
            (Warning, false),
            format!("On-target genetics liability ({})", sig.organ_system),
            sig.rationale.clone(),
        );
    }
    match inp.modality {
        DrugModality::Adc => eval_adc(
            &sym,
            inp.localization,
            &inp.expression,
            inp.adc.as_ref(),
            &mut flags,
        ),
        DrugModality::Degrader => eval_protac(
            &sym,
            inp.localization,
            inp.function_class,
            inp.protac.as_ref(),
            &mut flags,
        ),
        DrugModality::Rnai | DrugModality::Aso => eval_oligo(&sym, inp.oligo.as_ref(), &mut flags),
        DrugModality::Antibody | DrugModality::Bispecific => eval_biologic(
            &sym,
            inp.modality,
            inp.localization,
            &inp.expression,
            inp.biologic.as_ref(),
            &mut flags,
        ),
        DrugModality::Radioligand | DrugModality::CellTherapy
            if inp.localization.is_intracellular() || inp.localization == TL::Secreted =>
        {
            let (ml, loc) = (inp.modality.label(), inp.localization);
            kf(
                &mut flags,
                KS::TargetLocalizationMismatch,
                (Critical, true),
                format!("{ml} requires cell-surface target"),
                format!(
                    "{sym} is localized as {loc:?}, which is inaccessible to {ml} surface binding."
                ),
            );
        }
        DrugModality::SmallMolecule if inp.function_class == TF::ScaffoldingNonEnzymatic => {
            let d = format!(
                "{sym} is classified as a non-enzymatic scaffold; occupancy-driven small molecules often fail to ablate scaffolding signaling (consider PROTAC/degrader)."
            );
            kf(
                &mut flags,
                KS::TargetFunctionMismatch,
                (Warning, false),
                "Non-enzymatic scaffolding target for small molecule",
                d,
            );
        }
        _ => {}
    }

    let has_any = inp.localization != TL::Unknown
        || inp.function_class != TF::Unknown
        || inp.genetic_directionality != GD::Unverified
        || !inp.expression.normal_tissues.is_empty()
        || inp.expression.tumor_rna_tpm.is_some()
        || inp.adc.is_some()
        || inp.protac.is_some()
        || inp.oligo.is_some()
        || inp.biologic.is_some()
        || !inp.phewas_associations.is_empty()
        || !inp.safety_liabilities.is_empty();
    flags.sort_by(|a, b| {
        b.is_kill_switch
            .cmp(&a.is_kill_switch)
            .then_with(|| b.severity.cmp(&a.severity))
            .then_with(|| a.title.cmp(&b.title))
    });
    let (ksc, wc) = (
        flags.iter().filter(|f| f.is_kill_switch).count(),
        flags
            .iter()
            .filter(|f| !f.is_kill_switch && f.severity == Warning)
            .count(),
    );
    let sc = (dec!(100)
        - flags
            .iter()
            .map(|f| {
                if f.is_kill_switch {
                    dec!(40)
                } else if f.severity == Critical {
                    dec!(25)
                } else {
                    pick(f.severity == Warning, dec!(15), Decimal::ZERO)
                }
            })
            .sum::<Decimal>())
    .max(Decimal::ZERO);
    let (ver, rt) = if !has_any {
        (MFV::InsufficientData, RT::Moderate)
    } else if ksc > 0 {
        (MFV::KillSwitchTriggered, RT::High)
    } else if wc > 0 || sc < dec!(80) {
        (
            MFV::ConditionalFit,
            pick(wc >= 2 || sc < dec!(65), RT::High, RT::Moderate),
        )
    } else {
        (MFV::StrongFit, RT::Low)
    };
    let m = inp.modality.label();
    let sum = match ver {
        MFV::InsufficientData => {
            format!("Insufficient target/modality inputs to score {m} fit for {sym}.")
        }
        MFV::KillSwitchTriggered => {
            format!("{m} on {sym}: {ksc} hard kill-switch(es) triggered (score {sc}/100).")
        }
        MFV::ConditionalFit => {
            format!("{m} on {sym}: conditional fit with {wc} warning(s) (score {sc}/100).")
        }
        MFV::StrongFit => {
            format!("{m} on {sym}: strong biological & translational fit (score {sc}/100).")
        }
    };
    ModalityFitAssessment {
        target_symbol: sym,
        modality: inp.modality,
        verdict: ver,
        fit_score: sc,
        risk_tier: rt,
        kill_switch_count: ksc,
        flags,
        directionality_check: dc,
        phewas_tox_preview: px,
        summary: sum,
    }
}

fn eval_adc(
    sym: &str,
    loc: TL,
    ex: &TumorVsNormalExpression,
    adc: Option<&AdcFitParams>,
    fl: &mut Vec<ModalityKillSwitchFlag>,
) {
    if loc.is_intracellular() || loc == TL::Secreted {
        kf(
            fl,
            KS::TargetLocalizationMismatch,
            (Critical, true),
            "ADC target is not cell-surface localized",
            format!(
                "{sym} is {loc:?}; ADCs require cell-surface/transmembrane antigen engagement for targeted payload delivery."
            ),
        );
    }
    let (mut hs, mut ms, mut wr) = (Vec::new(), Vec::new(), None::<(Decimal, String)>);
    for nt in ex.normal_tissues.iter().filter(|n| is_vital(&n.organ)) {
        if nt.protein_level == Some(EL::High) || nt.rna_tpm.is_some_and(|t| t >= dec!(50)) {
            hs.push(nt.organ.clone());
        } else if nt.protein_level == Some(EL::Medium)
            || nt.rna_tpm.is_some_and(|t| t >= dec!(15) && t < dec!(50))
        {
            ms.push(nt.organ.clone());
        }
        if let (Some(tt), Some(np)) = (ex.tumor_rna_tpm, nt.rna_tpm.filter(|&v| v > Decimal::ZERO))
        {
            let r = (tt / np).round_dp(2);
            if wr.as_ref().is_none_or(|(x, _)| r < *x) {
                wr = Some((r, nt.organ.clone()));
            }
        }
    }
    if !hs.is_empty() || wr.as_ref().is_some_and(|(r, _)| *r < dec!(2.0)) {
        let rn = wr.as_ref().map_or_else(String::new, |(r, o)| {
            format!(" Worst tumor/normal ratio is {r}x in {o}.")
        });
        let orgs = if hs.is_empty() {
            "tumor/normal ratio < 2x".into()
        } else {
            hs.join(", ")
        };
        kf(
            fl,
            KS::NormalOrganAntigenSink,
            (Critical, true),
            "Severe normal-organ ADC antigen sink risk",
            format!(
                "{sym} shows high expression in vital normal organ(s) ({orgs}){rn} Narrow ADC therapeutic index."
            ),
        );
    } else if !ms.is_empty() || wr.as_ref().is_some_and(|(r, _)| *r < dec!(5.0)) {
        let orgs = if ms.is_empty() {
            "tumor/normal ratio < 5x".into()
        } else {
            ms.join(", ")
        };
        kf(
            fl,
            KS::NormalOrganAntigenSink,
            (Warning, false),
            "Moderate normal-organ ADC expression window",
            format!(
                "{sym} has moderate normal-organ expression ({orgs}); monitor for on-target ADC toxicity and TMDD."
            ),
        );
    }
    let Some(p) = adc else { return };
    match p.internalization_rate {
        Some(EL::None) => kf(
            fl,
            KS::InternalizationOrShedding,
            (Critical, true),
            "Non-internalizing ADC target",
            format!(
                "{sym} exhibits negligible receptor internalization; intracellular payload release is blocked unless non-internalizing extracellular cleavage is engineered."
            ),
        ),
        Some(EL::Low) if p.bystander_effect_expected != Some(true) => kf(
            fl,
            KS::InternalizationOrShedding,
            (Warning, false),
            "Low ADC target internalization rate",
            format!(
                "{sym} has slow internalization without confirmed bystander effect, risking sub-therapeutic intracellular payload accumulation."
            ),
        ),
        _ => {}
    }
    if p.soluble_shedding_present == Some(true) {
        kf(
            fl,
            KS::InternalizationOrShedding,
            (Warning, false),
            "Soluble antigen shedding decoy risk",
            format!(
                "Circulating shed {sym} ectodomain can sequester ADC in plasma, reducing tumor exposure and driving non-target clearance."
            ),
        );
    }
    if let Some(pl) = p.payload_class {
        let lb = pl.label();
        if p.prior_line_payload_classes.contains(&pl) {
            kf(
                fl,
                KS::PayloadCrossResistance,
                (Critical, true),
                format!("Same-class ADC payload cross-resistance ({lb})"),
                format!(
                    "Target population has prior-line exposure to {lb}; sequencing the same payload class risks rapid cross-resistance (efflux/target-site resistance) and attenuated ORR/PFS."
                ),
            );
        } else if pl.is_microtubule_family()
            && p.prior_line_payload_classes
                .iter()
                .any(|pr| pr.is_microtubule_family() && *pr != pl)
        {
            kf(
                fl,
                KS::PayloadCrossResistance,
                (Warning, false),
                "Microtubule payload family cross-resistance (MMAE/DM1)",
                format!(
                    "Program uses {lb} after prior microtubule ADC exposure; MMAE and DM1 share P-gp/MDR1 efflux and tubulin resistance mechanisms."
                ),
            );
        }
    }
}

fn eval_protac(
    sym: &str,
    loc: TL,
    fc: TF,
    pr: Option<&ProtacFitParams>,
    fl: &mut Vec<ModalityKillSwitchFlag>,
) {
    if loc == TL::Secreted {
        kf(
            fl,
            KS::TargetLocalizationMismatch,
            (Critical, true),
            "Secreted target incompatible with intracellular PROTAC/degrader",
            format!(
                "{sym} is secreted/extracellular; cytosolic E3 ubiquitin ligases (CRBN/VHL) and the 26S proteasome cannot degrade secreted targets."
            ),
        );
    } else if loc == TL::CellSurface {
        kf(
            fl,
            KS::TargetLocalizationMismatch,
            (Warning, false),
            "Cell-surface target constraint for cytosolic degrader",
            format!(
                "{sym} is cell-surface localized; standard CRBN/VHL degraders require an accessible cytosolic domain (otherwise require LYTAC/AbTAC lysosomal degradation)."
            ),
        );
    }
    if matches!(fc, TF::ScaffoldingNonEnzymatic | TF::TranscriptionFactor) {
        kf(
            fl,
            KS::TargetFunctionMismatch,
            (Info, false),
            "Strong degrader rationale on non-enzymatic/scaffolding target",
            format!(
                "{sym} is {fc:?}; event-driven degradation ablates scaffolding/transcriptional functions inaccessible to occupancy-driven inhibitors."
            ),
        );
    }
    let Some(p) = pr else { return };
    if let Some(lv @ (EL::None | EL::Low)) = p.e3_ligase_tissue_expression {
        let lig = p.e3_ligase.map_or("E3 ligase", |e| e.label());
        kf(
            fl,
            KS::E3LigaseExpressionGap,
            (Critical, true),
            format!("Insufficient {lig} expression in target tissue"),
            format!(
                "{lig} expression is {lv:?} in the target tissue, creating intrinsic resistance and poor ternary-complex ubiquitination of {sym}."
            ),
        );
    }
    if p.hook_effect_risk == Some(true) {
        kf(
            fl,
            KS::HookEffectOrDegradationConstraint,
            (Warning, false),
            "PROTAC hook-effect dosing window risk",
            format!(
                "High-concentration binary complex saturation (hook effect) flagged for {sym} degrader; requires tight PK/PD Cmax-Cmin window control."
            ),
        );
    }
    if p.ternary_complex_validated == Some(false) {
        kf(
            fl,
            KS::HookEffectOrDegradationConstraint,
            (Warning, false),
            "Unvalidated ternary complex cooperativity",
            format!(
                "No validated cooperative E3-degrader-{sym} ternary complex reported; cellular DC50/Dmax translation remains uncertain."
            ),
        );
    }
}

fn eval_oligo(sym: &str, oligo: Option<&OligoFitParams>, fl: &mut Vec<ModalityKillSwitchFlag>) {
    use DeliveryTissueRoute::*;
    let Some(p) = oligo else { return };
    match p.delivery_route {
        Some(HepaticGalNac) => kf(
            fl,
            KS::DeliveryFeasibilityBarrier,
            (Info, false),
            "Validated hepatic GalNAc delivery route",
            format!(
                "ASGPR-mediated GalNAc delivery for {sym} is clinically de-risked with durable hepatic knockdown."
            ),
        ),
        Some(CnsIntrathecal) => kf(
            fl,
            KS::DeliveryFeasibilityBarrier,
            (Warning, false),
            "CNS intrathecal oligo delivery constraint",
            format!(
                "Intrathecal administration for {sym} is clinically feasible but carries invasive lumbar-puncture burden and rostral-caudal CSF distribution gradients."
            ),
        ),
        Some(r @ (LungInhaled | MuscleConjugate)) => {
            let lb = r.label();
            kf(
                fl,
                KS::DeliveryFeasibilityBarrier,
                (Warning, false),
                format!("Emerging extra-hepatic delivery ({lb})"),
                format!(
                    "{lb} delivery for {sym} has higher endosomal-escape and tissue-penetration translational risk than hepatic GalNAc."
                ),
            );
        }
        Some(OcularIntravitreal) => kf(
            fl,
            KS::DeliveryFeasibilityBarrier,
            (Warning, false),
            "Local ocular intravitreal delivery burden",
            format!(
                "Intravitreal oligo delivery for {sym} avoids systemic barriers but requires repeat intraocular injection durability."
            ),
        ),
        Some(r @ (TumorSystemic | SystemicOther)) => {
            let lb = r.label();
            kf(
                fl,
                KS::DeliveryFeasibilityBarrier,
                (Critical, true),
                format!("Extra-hepatic delivery kill-switch ({lb})"),
                format!(
                    "Systemic extra-hepatic oligo delivery ({lb}) for {sym} faces severe endothelial, renal-clearance, and endosomal-escape barriers without a validated tissue-tropic conjugate."
                ),
            );
        }
        None => {
            if let Some(org) =
                p.target_organ.as_deref().map(str::trim).filter(|o| {
                    !o.is_empty() && !has_pipe(&o.to_ascii_lowercase(), "liver|hepatic")
                })
            {
                kf(
                    fl,
                    KS::DeliveryFeasibilityBarrier,
                    (Warning, false),
                    format!("Unspecified extra-hepatic delivery route ({org})"),
                    format!(
                        "Target organ '{org}' for {sym} is extra-hepatic; specify a validated delivery conjugate/route."
                    ),
                );
            }
        }
    }
    match p.mrna_turnover {
        Some(MrnaTurnoverRate::Slow) => kf(
            fl,
            KS::MrnaTurnoverMismatch,
            (Warning, false),
            "Slow target protein/mRNA turnover",
            format!(
                "Slow turnover of {sym} delays pharmacodynamic knockdown onset and can mask efficacy in short-duration clinical readouts."
            ),
        ),
        Some(MrnaTurnoverRate::Fast) => kf(
            fl,
            KS::MrnaTurnoverMismatch,
            (Info, false),
            "Fast mRNA turnover supports rapid knockdown readout",
            format!(
                "Rapid {sym} transcript turnover enables quick biomarker knockdown once RISC/RNase-H loading is achieved."
            ),
        ),
        _ => {}
    }
}

fn eval_biologic(
    sym: &str,
    m: DrugModality,
    loc: TL,
    ex: &TumorVsNormalExpression,
    bio: Option<&BiologicFitParams>,
    fl: &mut Vec<ModalityKillSwitchFlag>,
) {
    let ml = m.label();
    if loc.is_intracellular() {
        kf(
            fl,
            KS::TargetLocalizationMismatch,
            (Critical, true),
            format!("{ml} cannot engage intracellular target"),
            format!(
                "{sym} is intracellular ({loc:?}); standard mAbs and bispecifics cannot cross intact plasma membranes."
            ),
        );
    }
    let tce = bio.is_some_and(|b| b.is_t_cell_engager);
    let vit: Vec<_> = ex
        .normal_tissues
        .iter()
        .filter(|n| {
            is_vital(&n.organ)
                && (n.protein_level.is_some_and(|l| l.is_elevated())
                    || n.rna_tpm.is_some_and(|t| t >= dec!(20)))
        })
        .map(|n| n.organ.clone())
        .collect();
    if tce && !vit.is_empty() {
        let vs = vit.join(", ");
        kf(
            fl,
            KS::CytokineReleaseOrOffTumorSink,
            (Critical, true),
            "T-cell engager on-target off-tumor & CRS kill-switch",
            format!(
                "T-cell engager targeting {sym} overlaps elevated normal expression in vital organ(s) ({vs}); high risk of severe CRS and fatal on-target off-tumor cytotoxicity."
            ),
        );
    } else if tce {
        kf(
            fl,
            KS::CytokineReleaseOrOffTumorSink,
            (Warning, false),
            "T-cell engager CRS / step-up dosing liability",
            format!(
                "T-cell engaging bispecific on {sym} carries inherent CRS/ICANS risk requiring step-up dosing and inpatient monitoring."
            ),
        );
    } else if !vit.is_empty() || bio.is_some_and(|b| b.high_circulating_antigen_sink == Some(true))
    {
        let sink = if vit.is_empty() {
            "high circulating antigen".into()
        } else {
            vit.join(", ")
        };
        kf(
            fl,
            KS::CytokineReleaseOrOffTumorSink,
            (Warning, false),
            "Normal-organ or circulating antigen sink (TMDD)",
            format!(
                "{ml} targeting {sym} faces normal-tissue/circulating antigen sink ({sink}), potentially driving non-linear TMDD clearance and higher dosing requirements."
            ),
        );
    }
    if bio.is_some_and(|b| b.soluble_decoy_or_shedding == Some(true)) {
        kf(
            fl,
            KS::InternalizationOrShedding,
            (Warning, false),
            "Soluble decoy / receptor shedding risk",
            format!(
                "Soluble shed {sym} acts as a decoy sink in circulation, neutralizing {ml} binding before target-tissue engagement."
            ),
        );
    }
}

struct CandRoute {
    cat: EscapeRouteCategory,
    path: Vec<String>,
    gene: String,
    pw: String,
    risk: Decimal,
    sum: String,
}

fn ec(e: &PathwayInteractionEdge) -> Decimal {
    e.confidence
        .unwrap_or(dec!(0.70))
        .clamp(dec!(0.10), dec!(1.00))
}
fn sc_c(base: Decimal, conf: Decimal, bon: Decimal) -> Decimal {
    ((base * (dec!(0.60) + dec!(0.40) * conf)) + bon)
        .round_dp(1)
        .clamp(Decimal::ZERO, dec!(100))
}

fn m_gene(g: &str, toks: &[String]) -> Option<String> {
    let gn = norm_sym(g);
    (!gn.is_empty())
        .then(|| {
            toks.iter().find_map(|raw| {
                let u = raw.trim().to_ascii_uppercase();
                (!u.is_empty()
                    && (u == gn
                        || u.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                            .any(|p| p == gn)))
                .then(|| raw.trim().into())
            })
        })
        .flatten()
}

fn insuff(t: String, ta: Area, r: String) -> EscapePathwayStressTest {
    EscapePathwayStressTest {
        target_symbol: t,
        therapeutic_area: ta,
        status: EscapeStressTestStatus::InsufficientData,
        insufficient_data_reason: Some(r.clone()),
        top_routes: Vec::new(),
        overall_risk_tier: RT::Low,
        undefended_count: 0,
        summary: r,
    }
}

#[must_use]
pub fn stress_test_escape_pathways(inp: &EscapeStressTestInput) -> EscapePathwayStressTest {
    let tgt = norm_sym(&inp.target_symbol);
    if inp.therapeutic_area != Area::Oncology {
        return insuff(
            tgt,
            inp.therapeutic_area,
            format!(
                "Escape-pathway stress testing is strictly gated to oncology (received {}).",
                inp.therapeutic_area.as_str()
            ),
        );
    }
    if tgt.is_empty() || inp.edges.is_empty() {
        let r = if tgt.is_empty() {
            "Target gene symbol is empty; cannot evaluate escape pathways.".into()
        } else {
            format!(
                "No directed pathway interaction edges supplied for {tgt}; returning InsufficientData rather than fabricating bypasses."
            )
        };
        return insuff(tgt, inp.therapeutic_area, r);
    }

    let edges: Vec<_> = inp
        .edges
        .iter()
        .filter_map(|e| {
            let (s, d) = (norm_sym(&e.source_symbol), norm_sym(&e.target_symbol));
            (!s.is_empty() && !d.is_empty() && s != d).then(|| PathwayInteractionEdge {
                source_symbol: s,
                target_symbol: d,
                ..e.clone()
            })
        })
        .collect();
    let mut out_m: BTreeMap<String, Vec<&PathwayInteractionEdge>> = BTreeMap::new();
    let mut in_m = out_m.clone();
    for e in &edges {
        out_m.entry(e.source_symbol.clone()).or_default().push(e);
        in_m.entry(e.target_symbol.clone()).or_default().push(e);
    }

    let mut cands = Vec::new();
    let mut add_c = |cat, path, gene, pw: &str, rsk, sum| {
        cands.push(CandRoute {
            cat,
            path,
            gene,
            pw: pw.into(),
            risk: rsk,
            sum,
        })
    };
    for e in edges
        .iter()
        .filter(|e| e.edge_kind == PathwayEdgeKind::CompensatesParallel)
    {
        let by = if e.source_symbol == tgt {
            &e.target_symbol
        } else if e.target_symbol == tgt {
            &e.source_symbol
        } else {
            continue;
        };
        let pw = &e.pathway_name;
        add_c(
            ERC::ParallelCompensatory,
            vec![tgt.clone(), by.clone()],
            by.clone(),
            pw,
            sc_c(dec!(84), ec(e), dec!(4)),
            format!(
                "{by} provides a direct parallel compensatory bypass around {tgt} inhibition in {pw}."
            ),
        );
    }
    if let Some(h1) = out_m.get(&tgt) {
        for e1 in h1 {
            let (mid, c1, pw1) = (&e1.target_symbol, ec(e1), &e1.pathway_name);
            if e1.edge_kind == PathwayEdgeKind::Activates {
                if let Some(inc) = in_m.get(mid) {
                    for alt in inc.iter().filter(|a| {
                        a.source_symbol != tgt && a.edge_kind == PathwayEdgeKind::Activates
                    }) {
                        let (asrc, apw) = (&alt.source_symbol, &alt.pathway_name);
                        add_c(
                            ERC::ParallelCompensatory,
                            vec![tgt.clone(), asrc.clone(), mid.clone()],
                            asrc.clone(),
                            apw,
                            sc_c(dec!(82), (c1 + ec(alt)) / dec!(2), dec!(3)),
                            format!(
                                "Parallel receptor/node {asrc} bypasses {tgt} blockade by independently activating shared downstream effector {mid} ({apw})."
                            ),
                        );
                    }
                }
                if let Some(h2) = out_m.get(mid) {
                    for e2 in h2.iter().filter(|x| x.target_symbol != tgt) {
                        let (av, dt, pw2) =
                            ((c1 + ec(e2)) / dec!(2), &e2.target_symbol, &e2.pathway_name);
                        if e2.edge_kind == PathwayEdgeKind::Activates {
                            add_c(
                                ERC::DownstreamReactivation,
                                vec![tgt.clone(), mid.clone(), dt.clone()],
                                mid.clone(),
                                pw2,
                                sc_c(dec!(76), av, Decimal::ZERO),
                                format!(
                                    "Downstream reactivation via {mid} -> {dt} can restore pathway flux independent of upstream {tgt} inhibition ({pw2})."
                                ),
                            );
                        } else if matches!(
                            e2.edge_kind,
                            PathwayEdgeKind::FeedbackLoop | PathwayEdgeKind::Inhibits
                        ) {
                            add_c(
                                ERC::UpstreamFeedback,
                                vec![tgt.clone(), mid.clone(), dt.clone()],
                                dt.clone(),
                                pw2,
                                sc_c(dec!(72), av, Decimal::ZERO),
                                format!(
                                    "Inhibiting {tgt} relieves {mid}-mediated negative feedback on {dt}, driving rebound signaling ({pw2})."
                                ),
                            );
                        }
                    }
                }
            }
            if e1.edge_kind == PathwayEdgeKind::FeedbackLoop {
                add_c(
                    ERC::UpstreamFeedback,
                    vec![tgt.clone(), mid.clone()],
                    mid.clone(),
                    pw1,
                    sc_c(dec!(74), c1, dec!(2)),
                    format!(
                        "Direct feedback loop between {tgt} and {mid} can trigger rebound pathway activation upon target inhibition ({pw1})."
                    ),
                );
            }
        }
    }
    if let Some(inc) = in_m.get(&tgt) {
        for e in inc
            .iter()
            .filter(|e| e.edge_kind == PathwayEdgeKind::FeedbackLoop)
        {
            let (sr, pw) = (&e.source_symbol, &e.pathway_name);
            add_c(
                ERC::UpstreamFeedback,
                vec![sr.clone(), tgt.clone()],
                sr.clone(),
                pw,
                sc_c(dec!(73), ec(e), dec!(2)),
                format!(
                    "Upstream feedback regulator {sr} can drive adaptive rebound reactivation of {tgt} signaling ({pw})."
                ),
            );
        }
    }
    if cands.is_empty() {
        return insuff(
            tgt.clone(),
            inp.therapeutic_area,
            format!(
                "Supplied pathway edges contain no connected 2-hop escape routes around {tgt}; returning InsufficientData."
            ),
        );
    }

    let mut best: BTreeMap<(String, ERC), CandRoute> = BTreeMap::new();
    for c in cands {
        let k = (c.gene.clone(), c.cat);
        if best.get(&k).is_none_or(|x| c.risk > x.risk) {
            best.insert(k, c);
        }
    }
    let mut ranked: Vec<_> = best.into_values().collect();
    ranked.sort_by(|a, b| {
        b.risk
            .cmp(&a.risk)
            .then_with(|| a.gene.cmp(&b.gene))
            .then_with(|| a.cat.as_str().cmp(b.cat.as_str()))
    });
    ranked.truncate(3);

    let top: Vec<_> = ranked.into_iter().enumerate().map(|(i, c)| {
        let nds: Vec<_> = c.path.iter().map(String::as_str).filter(|n| *n != tgt).collect();
        let g = &c.gene;
        let (st, rat) = if let Some(m) = nds.iter().find_map(|x| m_gene(x, &inp.combination_targets)) {
            (EDS::ComboDefended, format!("Regimen co-targets {m}, directly defending against {g} escape."))
        } else if let Some(m) = nds.iter().find_map(|x| m_gene(x, &inp.excluded_biomarkers)) {
            (EDS::BiomarkerExcluded, format!("Trial eligibility excludes biomarker '{m}', mitigating pre-existing {g} escape clones."))
        } else {
            let lb = c.cat.label();
            (EDS::UndefendedEscape, format!("No combination co-target or eligibility exclusion covers {g} ({lb})."))
        };
        EscapeRouteRank { rank: (i + 1) as u8, category: c.cat, node_path: c.path, escape_gene: c.gene, pathway_name: c.pw, risk_score: c.risk, defense_status: st, defense_rationale: rat, mechanism_summary: c.sum }
    }).collect();
    let undef = top
        .iter()
        .filter(|r| r.defense_status == EDS::UndefendedEscape)
        .count();
    let max_u = top
        .iter()
        .filter(|r| r.defense_status == EDS::UndefendedEscape)
        .map(|r| r.risk_score)
        .max()
        .unwrap_or(Decimal::ZERO);
    let rt = if undef >= 2 || max_u >= dec!(75) {
        RT::High
    } else {
        pick(undef == 1, RT::Moderate, RT::Low)
    };
    let tl = top.len();
    EscapePathwayStressTest {
        target_symbol: tgt.clone(),
        therapeutic_area: inp.therapeutic_area,
        status: EscapeStressTestStatus::Evaluated,
        insufficient_data_reason: None,
        top_routes: top,
        overall_risk_tier: rt,
        undefended_count: undef,
        summary: format!(
            "{tgt} escape-pathway stress test ({rt} risk): ranked {tl} route(s), {undef} undefended."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bi(t: &str, m: DrugModality, a: TA) -> ModalityFitInput {
        ModalityFitInput {
            target_symbol: t.into(),
            modality: m,
            action_type: a,
            therapeutic_area: Area::Oncology,
            localization: TL::CellSurface,
            function_class: TF::ReceptorSignaling,
            expression: TumorVsNormalExpression::default(),
            genetic_directionality: GD::GainOfFunctionInhibit,
            genetic_constraint: None,
            safety_liabilities: Vec::new(),
            phewas_associations: Vec::new(),
            adc: None,
            protac: None,
            oligo: None,
            biologic: None,
        }
    }
    fn nt(o: &str, t: &str, tpm: Decimal, p: Option<EL>) -> NormalTissueExpression {
        NormalTissueExpression {
            gene_symbol: "ERBB2".into(),
            organ: o.into(),
            tissue_name: t.into(),
            rna_tpm: Some(tpm),
            protein_level: p,
            source: "gtex_v8".into(),
        }
    }
    fn edge(s: &str, d: &str, k: PathwayEdgeKind, pw: &str, c: Decimal) -> PathwayInteractionEdge {
        PathwayInteractionEdge {
            source_symbol: s.into(),
            target_symbol: d.into(),
            edge_kind: k,
            pathway_id: "R-HSA-177929".into(),
            pathway_name: pw.into(),
            confidence: Some(c),
            source_database: "reactome".into(),
        }
    }
    fn has_ks(r: &ModalityFitAssessment, cat: KS, ks: bool) -> bool {
        r.flags
            .iter()
            .any(|f| f.category == cat && f.is_kill_switch == ks)
    }

    #[test]
    fn adc_kill_switches_trigger_on_antigen_sink_and_same_class_payload_overlap() {
        let mut inp = bi("HER3", DrugModality::Adc, TA::Binder);
        inp.expression = TumorVsNormalExpression {
            tumor_rna_tpm: Some(dec!(80)),
            tumor_protein_level: Some(EL::High),
            normal_tissues: vec![nt("lung", "Lung", dec!(60), Some(EL::High))],
        };
        inp.adc = Some(AdcFitParams {
            payload_class: Some(AdcPayloadClass::Topo1Inhibitor),
            prior_line_payload_classes: vec![AdcPayloadClass::Topo1Inhibitor],
            internalization_rate: Some(EL::High),
            soluble_shedding_present: Some(true),
            bystander_effect_expected: Some(true),
        });
        let r = evaluate_modality_fit(&inp);
        assert!(
            r.verdict == MFV::KillSwitchTriggered
                && r.risk_tier == RT::High
                && r.kill_switch_count >= 2
        );
        assert!(
            has_ks(&r, KS::NormalOrganAntigenSink, true)
                && has_ks(&r, KS::PayloadCrossResistance, true)
                && r.flags
                    .iter()
                    .any(|f| f.category == KS::InternalizationOrShedding)
        );
    }

    #[test]
    fn adc_microtubule_mmae_after_dm1_flags_cross_resistance_warning() {
        let mut inp = bi("TROP2", DrugModality::Adc, TA::Binder);
        inp.expression.tumor_rna_tpm = Some(dec!(120));
        inp.adc = Some(AdcFitParams {
            payload_class: Some(AdcPayloadClass::MicrotubuleMmae),
            prior_line_payload_classes: vec![AdcPayloadClass::MicrotubuleDm1],
            internalization_rate: Some(EL::Medium),
            soluble_shedding_present: Some(false),
            bystander_effect_expected: Some(true),
        });
        let r = evaluate_modality_fit(&inp);
        assert!(r.verdict == MFV::ConditionalFit && has_ks(&r, KS::PayloadCrossResistance, false));
    }

    #[test]
    fn protac_kill_switches_on_low_e3_ligase_and_secreted_target() {
        let mut inp = bi("IRAK4", DrugModality::Degrader, TA::Degrader);
        (inp.localization, inp.function_class) =
            (TL::IntracellularCytoplasmic, TF::ScaffoldingNonEnzymatic);
        inp.protac = Some(ProtacFitParams {
            e3_ligase: Some(E3LigaseClass::Crbn),
            e3_ligase_tissue_expression: Some(EL::Low),
            hook_effect_risk: Some(true),
            ternary_complex_validated: Some(true),
        });
        let r = evaluate_modality_fit(&inp);
        assert!(
            r.verdict == MFV::KillSwitchTriggered
                && has_ks(&r, KS::E3LigaseExpressionGap, true)
                && has_ks(&r, KS::HookEffectOrDegradationConstraint, false)
        );
        assert!(
            r.flags
                .iter()
                .any(|f| f.category == KS::TargetFunctionMismatch && f.severity == Info)
        );
        inp.localization = TL::Secreted;
        assert!(has_ks(
            &evaluate_modality_fit(&inp),
            KS::TargetLocalizationMismatch,
            true
        ));
    }

    #[test]
    fn oligo_hepatic_galnac_strong_fit_vs_systemic_tumor_kill_switch() {
        let mut hep = bi("PCSK9", DrugModality::Rnai, TA::GeneSilencer);
        (hep.therapeutic_area, hep.genetic_directionality) =
            (Area::Cardiometabolic, GD::LossOfFunctionProtect);
        hep.oligo = Some(OligoFitParams {
            delivery_route: Some(DeliveryTissueRoute::HepaticGalNac),
            target_organ: Some("liver".into()),
            mrna_turnover: Some(MrnaTurnoverRate::Fast),
            conjugate_or_carrier: Some("GalNAc".into()),
        });
        let rh = evaluate_modality_fit(&hep);
        assert!(rh.verdict == MFV::StrongFit && rh.fit_score == dec!(100));
        let mut tum = bi("KRAS", DrugModality::Aso, TA::GeneSilencer);
        tum.oligo = Some(OligoFitParams {
            delivery_route: Some(DeliveryTissueRoute::TumorSystemic),
            target_organ: Some("pancreas".into()),
            mrna_turnover: Some(MrnaTurnoverRate::Slow),
            conjugate_or_carrier: None,
        });
        let rt = evaluate_modality_fit(&tum);
        assert!(
            rt.verdict == MFV::KillSwitchTriggered
                && has_ks(&rt, KS::DeliveryFeasibilityBarrier, true)
                && has_ks(&rt, KS::MrnaTurnoverMismatch, false)
        );
    }

    #[test]
    fn biologic_tce_kill_switch_on_intracellular_or_vital_organ_overlap() {
        let mut tce = bi("DLL3", DrugModality::Bispecific, TA::Antibody);
        tce.expression.normal_tissues = vec![nt(
            "heart",
            "Heart - Left Ventricle",
            dec!(35),
            Some(EL::Medium),
        )];
        tce.biologic = Some(BiologicFitParams {
            is_t_cell_engager: true,
            soluble_decoy_or_shedding: Some(true),
            high_circulating_antigen_sink: Some(false),
            fc_effector_active: Some(false),
        });
        let r = evaluate_modality_fit(&tce);
        assert!(
            r.verdict == MFV::KillSwitchTriggered
                && has_ks(&r, KS::CytokineReleaseOrOffTumorSink, true)
                && has_ks(&r, KS::InternalizationOrShedding, false)
        );
        let mut intra = bi("TP53", DrugModality::Antibody, TA::Antibody);
        intra.localization = TL::IntracellularNuclear;
        let ri = evaluate_modality_fit(&intra);
        assert!(
            ri.verdict == MFV::KillSwitchTriggered
                && has_ks(&ri, KS::TargetLocalizationMismatch, true)
        );
    }

    #[test]
    fn genetic_directionality_polarity_mismatch_triggers_kill_switch() {
        use DirectionalityConcordance::*;
        for (gd, act, exp) in [
            (
                GD::LossOfFunctionDisease,
                TA::Inhibitor,
                DiscordantKillSwitch,
            ),
            (
                GD::LossOfFunctionDisease,
                TA::Degrader,
                DiscordantKillSwitch,
            ),
            (GD::GainOfFunctionInhibit, TA::Agonist, DiscordantKillSwitch),
            (GD::LossOfFunctionProtect, TA::Inhibitor, Concordant),
        ] {
            assert_eq!(evaluate_genetic_directionality(gd, act).concordance, exp);
        }
        let mut inp = bi("BRCA1", DrugModality::SmallMolecule, TA::Inhibitor);
        inp.genetic_directionality = GD::LossOfFunctionDisease;
        let fit = evaluate_modality_fit(&inp);
        assert!(
            fit.verdict == MFV::KillSwitchTriggered
                && has_ks(&fit, KS::GeneticDirectionalityMismatch, true)
        );
    }

    #[test]
    fn phewas_tox_preview_synthesizes_genetics_and_constraint() {
        let pv = preview_phewas_on_target_tox(
            "ERBB2",
            &[PhewasAssociation {
                phenotype: "Dilated cardiomyopathy".into(),
                organ_system: "heart".into(),
                p_value_neg_log10: Some(dec!(9.4)),
                effect_direction: Some("lof_risk".into()),
                is_severe_adverse: true,
                source: "ukb_phewas".into(),
            }],
            &[],
            &[],
            Some(&TargetGeneticConstraint {
                pli: Some(dec!(0.98)),
                loeuf: Some(dec!(0.22)),
                oe_lof: Some(dec!(0.15)),
            }),
        );
        assert!(
            pv.risk_tier == RT::High
                && pv.high_constraint_warning
                && pv.signals.len() == 1
                && pv.signals[0].severity == Critical
        );
    }

    #[test]
    fn escape_pathway_stress_test_ranks_top_3_and_evaluates_defenses() {
        use PathwayEdgeKind::*;
        let edges = vec![
            edge("EGFR", "PIK3CA", Activates, "Signaling by EGFR", dec!(0.95)),
            edge("MET", "PIK3CA", Activates, "Signaling by MET", dec!(0.92)),
            edge(
                "EGFR",
                "ERBB3",
                CompensatesParallel,
                "Signaling by ERBB2/3",
                dec!(0.90),
            ),
            edge("EGFR", "KRAS", Activates, "MAPK cascade", dec!(0.90)),
            edge("KRAS", "RAF1", Activates, "MAPK cascade", dec!(0.88)),
            edge(
                "DUSP6",
                "EGFR",
                FeedbackLoop,
                "MAPK negative feedback",
                dec!(0.80),
            ),
        ];
        let r = stress_test_escape_pathways(&EscapeStressTestInput {
            target_symbol: "EGFR".into(),
            therapeutic_area: Area::Oncology,
            edges,
            combination_targets: vec!["MET".into()],
            excluded_biomarkers: vec!["KRAS G12C".into()],
        });
        assert!(
            r.status == EscapeStressTestStatus::Evaluated
                && r.top_routes.len() == 3
                && r.top_routes[0].rank == 1
                && r.top_routes[1].rank == 2
                && r.top_routes[2].rank == 3
        );
        let bg = |g: &str| r.top_routes.iter().find(|x| x.escape_gene == g).unwrap();
        assert!(
            bg("ERBB3").defense_status == EDS::UndefendedEscape
                && bg("ERBB3").category == ERC::ParallelCompensatory
        );
        assert!(
            bg("MET").defense_status == EDS::ComboDefended
                && bg("KRAS").defense_status == EDS::BiomarkerExcluded
                && bg("KRAS").category == ERC::DownstreamReactivation
        );
        assert!(r.undefended_count == 1 && r.overall_risk_tier == RT::High);
    }

    #[test]
    fn escape_pathway_stress_test_returns_insufficient_data_outside_oncology_or_when_empty() {
        for (sym, area, edges) in [
            (
                "PCSK9",
                Area::Cardiometabolic,
                vec![edge(
                    "PCSK9",
                    "LDLR",
                    PathwayEdgeKind::Inhibits,
                    "LDL clearance",
                    dec!(0.9),
                )],
            ),
            ("EGFR", Area::Oncology, Vec::new()),
            (
                "EGFR",
                Area::Oncology,
                vec![edge(
                    "CDK4",
                    "RB1",
                    PathwayEdgeKind::Inhibits,
                    "Cell cycle",
                    dec!(0.9),
                )],
            ),
        ] {
            let r = stress_test_escape_pathways(&EscapeStressTestInput {
                target_symbol: sym.into(),
                therapeutic_area: area,
                edges,
                combination_targets: Vec::new(),
                excluded_biomarkers: Vec::new(),
            });
            assert!(
                r.status == EscapeStressTestStatus::InsufficientData && r.top_routes.is_empty()
            );
        }
    }
}
