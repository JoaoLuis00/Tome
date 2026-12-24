use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use rust_decimal::{Decimal, dec};

use crate::domain::silent_conviction::{
    ConvictionTier as CT, DivergenceClassification as DC, ExtensionProgramKind as EP,
    JobFunctionCategory as JF, PatentSignalKind as PK, SignalCategory as SC, SignalDirection as SD,
    *,
};
use crate::engine::math::{clamp_score, has_pipe, pick, within_days};

const NEUTRAL: Decimal = dec!(50);

const CENTERS: &[(&str, &str)] = &[
    ("MD Anderson Cancer Center", "md anderson|m.d. anderson"),
    (
        "Memorial Sloan Kettering",
        "memorial sloan kettering|sloan-kettering|mskcc",
    ),
    ("Dana-Farber Cancer Institute", "dana-farber|dana farber"),
    ("Mayo Clinic", "mayo clinic"),
    ("Stanford University", "stanford"),
    ("Johns Hopkins", "johns hopkins|sidney kimmel"),
    (
        "UCSF",
        "ucsf|university of california, san francisco|university of california san francisco",
    ),
    (
        "Massachusetts General Hospital",
        "massachusetts general|mass general",
    ),
    ("Harvard Medical School", "harvard medical"),
    ("Brigham and Women's Hospital", "brigham and women"),
    ("Fred Hutchinson Cancer Center", "fred hutch"),
    (
        "University of Pennsylvania",
        "university of pennsylvania|penn medicine|abramson cancer",
    ),
    ("University of Chicago", "university of chicago"),
    ("Columbia University", "columbia university"),
    ("Weill Cornell Medicine", "weill cornell"),
    ("Cleveland Clinic", "cleveland clinic"),
    ("City of Hope", "city of hope"),
    ("Gustave Roussy", "gustave roussy"),
    ("The Royal Marsden", "royal marsden"),
    ("Broad Institute", "broad institute"),
    (
        "NIH / NCI",
        "national cancer institute|national institutes of health",
    ),
];

#[must_use]
pub fn match_tier1_center(inst: &str) -> Option<&'static str> {
    let lo = inst.trim().to_ascii_lowercase();
    (!lo.is_empty())
        .then(|| {
            CENTERS
                .iter()
                .find(|(_, ps)| has_pipe(&lo, ps))
                .map(|(c, _)| *c)
        })
        .flatten()
}

fn j_lo(a: &str, b: Option<&str>) -> String {
    let al = a.trim().to_ascii_lowercase();
    match b.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) => {
            let el = e.to_ascii_lowercase();
            format!("{al} {el}")
        }
        None => al,
    }
}

#[must_use]
pub fn classify_job_function(title: &str, dept: Option<&str>) -> JF {
    let c = j_lo(title, dept);
    if c == "msl" {
        return JF::RegulatoryMedicalAffairs;
    }
    const RULES: &[(&str, JF)] = &[
        (
            "commercial|launch|market access|pricing|reimbursement|payer|sales|territory manager|account executive|account director|brand director|brand manager|product marketing|commercial operations|patient services|hub services|field reimbursement|trade and distribution|managed markets|national account",
            JF::CommercialLaunch,
        ),
        (
            "cmc|chemistry, manufacturing|chemistry manufacturing|manufacturing|process development|process chemistry|analytical development|drug product|drug substance|formulation|supply chain|technical operations|tech ops|gmp|cgmp|quality assurance|quality control|qa/qc|fill finish|fill-finish|bioprocess|scale-up|cdmo|validation engineer",
            JF::CmcManufacturing,
        ),
        (
            "medical science liaison| msl|msl |msl,|msl-|medical affairs|regulatory affairs|regulatory strategy|regulatory operations|pharmacovigilance|drug safety|medical director|heor|health economics|medical information|nda|bla |submission lead",
            JF::RegulatoryMedicalAffairs,
        ),
        (
            "scientist|research|discovery|biology|pharmacology|toxicology|translational|bioinformatics|computational|medicinal chemistry|preclinical|clinical trial|clinical operations|clinical development|biostatistic|immunology|oncology|assay",
            JF::ResearchDevelopment,
        ),
    ];
    RULES
        .iter()
        .find(|&&(k, _)| has_pipe(&c, k))
        .map_or(JF::GeneralAdmin, |x| x.1)
}

#[must_use]
pub fn classify_patent_signal(title: &str, abs_txt: Option<&str>) -> PK {
    let c = j_lo(title, abs_txt);
    const RULES: &[(&str, PK)] = &[
        (
            "polymorph|crystalline form|crystal form|solid form|solid state form|solid-state form|x-ray powder diffraction|xrpd|hydrate form|anhydrous form|amorphous dispersion|amorphous solid",
            PK::PolymorphCrystalline,
        ),
        (
            "co-crystal|cocrystal|pharmaceutically acceptable salt|mesylate salt|tosylate salt|maleate salt|fumarate salt|succinate salt|besylate salt|tartrate salt|hydrochloride salt|salts thereof|salt forms",
            PK::SaltCocrystal,
        ),
        (
            "pharmaceutical formulation|pharmaceutical composition|dosage form|dosing regimen|oral formulation|tablet formulation|capsule formulation|lyophilized formulation|subcutaneous formulation|liquid formulation|extended-release|extended release|sustained release|controlled release|autoinjector|pre-filled syringe|drug delivery device",
            PK::FormulationDosing,
        ),
        (
            "process for preparing|process for the preparation|method of manufacturing|synthetic process|large-scale synthesis|purification process|intermediates for|scalable synthesis",
            PK::ProcessChemistryCmc,
        ),
        (
            "compounds|inhibitors of|agonists of|antagonists of|antibodies binding|monoclonal antibody|conjugates|methods of treating",
            PK::CompositionOfMatter,
        ),
    ];
    RULES
        .iter()
        .find(|&&(k, _)| has_pipe(&c, k))
        .map_or(PK::Other, |x| x.1)
}

fn ext_kind(tr: &TrialRegistryRecord) -> Option<EP> {
    let (tl, st) = (
        tr.title.to_ascii_lowercase(),
        tr.study_type.as_deref().unwrap_or("").to_ascii_lowercase(),
    );
    if has_pipe(&st, "expanded_access|expanded access")
        || has_pipe(
            &tl,
            "expanded access|compassionate use|early access program|managed access|(eap)| eap ",
        )
    {
        Some(EP::ExpandedAccessProgram)
    } else if has_pipe(
        &tl,
        "open-label extension|open label extension|long-term extension|long term extension|extension study|(ole)| ole ",
    ) || tl.ends_with(" ole")
    {
        Some(EP::OpenLabelExtension)
    } else if has_pipe(
        &tl,
        "rollover|roll-over|long-term follow-up|long term follow-up",
    ) {
        Some(EP::RolloverStudy)
    } else {
        None
    }
}

fn inactive_st(s: Option<&str>) -> bool {
    matches!(
        s.unwrap_or("").trim().to_ascii_uppercase().as_str(),
        "TERMINATED" | "WITHDRAWN" | "SUSPENDED" | "NO_LONGER_AVAILABLE"
    )
}

#[must_use]
pub fn evaluate_ole_eap_spawns(
    trials: &[TrialRegistryRecord],
    piv_d: Option<NaiveDate>,
) -> OleEapAssessment {
    let by_nct: BTreeMap<_, _> = trials
        .iter()
        .map(|t| (t.nct_id.trim().to_ascii_uppercase(), t))
        .collect();
    let fb = piv_d.map(|d| (None, d)).or_else(|| {
        trials
            .iter()
            .filter(|t| ext_kind(t).is_none())
            .filter_map(|t| {
                t.primary_completion_date
                    .map(|d| (Some(t.nct_id.clone()), d))
            })
            .max_by_key(|(_, d)| *d)
    });
    let (mut evs, mut pre, mut eap_pre, mut ml) = (Vec::new(), 0u32, false, 0i64);
    for t in trials.iter().filter(|t| !inactive_st(t.status.as_deref())) {
        let Some(kind) = ext_kind(t) else { continue };
        let sd = t.first_posted_date.or(t.start_date);
        let (pnct, ppcd) = if let Some(pid) = &t.linked_parent_nct_id {
            let n = pid.trim().to_ascii_uppercase();
            (
                Some(n.clone()),
                by_nct
                    .get(&n)
                    .and_then(|p| p.primary_completion_date)
                    .or(piv_d),
            )
        } else if let Some((ref fid, d)) = fb {
            (fid.clone(), Some(d))
        } else {
            (None, None)
        };
        let dbr = sd.zip(ppcd).map(|(s, p)| (p - s).num_days());
        if let Some(d) = dbr.filter(|&d| d > 0) {
            pre += 1;
            eap_pre |= kind == EP::ExpandedAccessProgram;
            ml = ml.max(d);
        }
        let (kl, nid) = (kind.label(), &t.nct_id);
        let rat = match dbr {
            Some(d) if d > 0 => format!(
                "{kl} ({nid}) spawned {d} days before primary readout — signals internal confidence in ongoing efficacy/tolerability."
            ),
            Some(d) => {
                let da = d.abs();
                format!(
                    "{kl} ({nid}) posted {da} days after primary completion date (post-readout extension)."
                )
            }
            None => format!(
                "{kl} ({nid}) detected without complete spawn/readout dates for lead-time verification."
            ),
        };
        evs.push(OleEapSpawnEvent {
            nct_id: nid.clone(),
            kind,
            parent_nct_id: pnct,
            spawn_date: sd,
            parent_primary_completion_date: ppcd,
            days_before_readout: dbr,
            rationale: rat,
        });
    }
    let tot = evs.len() as u32;
    let sub = if pre >= 2 {
        clamp_score(
            dec!(92)
                + pick(eap_pre, dec!(4), Decimal::ZERO)
                + pick(ml >= 90, dec!(4), Decimal::ZERO),
        )
    } else if pre == 1 {
        clamp_score(
            dec!(80)
                + pick(eap_pre, dec!(6), Decimal::ZERO)
                + pick(ml >= 60, dec!(4), Decimal::ZERO),
        )
    } else if tot > 0 {
        clamp_score(dec!(62) + Decimal::from((tot - 1).min(2)) * dec!(4))
    } else {
        NEUTRAL
    };
    OleEapAssessment {
        spawn_detected: tot > 0,
        pre_readout_spawn_count: pre,
        total_extension_count: tot,
        events: evs,
        sub_score: sub,
    }
}

fn p_rank(ph: Option<&str>) -> Option<u8> {
    let p = ph?.trim().to_ascii_uppercase().replace([' ', '-'], "");
    if (p.contains("PHASE3") && p.contains("PHASE2")) || p.contains("2/3") {
        Some(4)
    } else if p.contains("PHASE3") || p == "3" || p == "III" {
        Some(5)
    } else if (p.contains("PHASE2") && p.contains("PHASE1")) || p.contains("1/2") {
        Some(2)
    } else if p.contains("PHASE2") || p == "2" || p == "II" {
        Some(3)
    } else if p.contains("PHASE1") || p == "1" || p == "I" {
        Some(1)
    } else {
        None
    }
}

#[must_use]
pub fn evaluate_pull_in_upsize(deltas: &[TrialTrajectoryDelta]) -> PullInUpsizeAssessment {
    if deltas.is_empty() {
        return PullInUpsizeAssessment {
            overall_classification: DC::Neutral,
            bullish_divergences: 0,
            bearish_divergences: 0,
            findings: Vec::new(),
            sub_score: NEUTRAL,
        };
    }
    let (mut finds, mut sum, mut bn, mut rn) =
        (Vec::with_capacity(deltas.len()), Decimal::ZERO, 0u32, 0u32);
    let (mut bpu, mut bpd, mut bpe, mut bs, mut brs, mut mix) =
        (false, false, false, false, false, false);
    for d in deltas {
        let sh = d
            .previous_primary_completion
            .zip(d.current_primary_completion)
            .map(|(p, c)| (c - p).num_days());
        let (ed, edp) = match (d.previous_enrollment, d.current_enrollment) {
            (Some(p), Some(c)) if p > 0 => {
                let df = i64::from(c) - i64::from(p);
                (
                    Some(df),
                    Some((Decimal::from(df) * dec!(100) / Decimal::from(p)).round_dp(2)),
                )
            }
            (Some(p), Some(c)) => (Some(i64::from(c) - i64::from(p)), None),
            _ => (None, None),
        };
        let pe = p_rank(d.previous_phase.as_deref())
            .zip(p_rank(d.current_phase.as_deref()))
            .is_some_and(|(p, c)| c > p);
        let (pi, po) = (sh.is_some_and(|x| x <= -30), sh.is_some_and(|x| x >= 45));
        let (up, dn) = (
            edp.is_some_and(|p| p >= dec!(10)) || ed.is_some_and(|x| x >= 20),
            edp.is_some_and(|p| p <= dec!(-10)) || ed.is_some_and(|x| x <= -20),
        );
        let nid = &d.nct_id;
        let (cls, sc, rat) = if pi && (up || pe) {
            (bn, bpu) = (bn + 1, true);
            let bon = pick(
                sh.is_some_and(|x| x <= -90) && edp.is_some_and(|p| p >= dec!(20)),
                dec!(6),
                Decimal::ZERO,
            );
            let sa = sh.unwrap_or(0).abs();
            (
                DC::BullishPullInUpsize,
                clamp_score(dec!(92) + bon),
                format!(
                    "{nid} pulled primary completion in by {sa} days while expanding enrollment/scope — strong operational acceleration."
                ),
            )
        } else if po && dn {
            (rn, bpd) = (rn + 1, true);
            let pen = pick(
                sh.is_some_and(|x| x >= 120) && edp.is_some_and(|p| p <= dec!(-20)),
                dec!(6),
                Decimal::ZERO,
            );
            let sv = sh.unwrap_or(0);
            (
                DC::BearishPushOutDownsize,
                clamp_score(dec!(14) - pen),
                format!(
                    "{nid} pushed primary completion out by {sv} days while cutting enrollment — retrenchment / enrollment-difficulty warning."
                ),
            )
        } else if pe && !po && !dn {
            (bn, bpe) = (bn + 1, true);
            let (pp, cp) = (
                d.previous_phase.as_deref().unwrap_or("prior"),
                d.current_phase.as_deref().unwrap_or("current"),
            );
            (
                DC::BullishPhaseExpansion,
                dec!(84),
                format!("{nid} expanded trial phase ({pp} -> {cp}) without timeline slippage."),
            )
        } else if (pi && dn) || (po && up) || (pe && (po || dn)) {
            mix = true;
            (
                DC::MixedSignal,
                dec!(48),
                format!(
                    "{nid} shows mixed trajectory adjustments (timeline vs. enrollment/phase moving in opposite directions)."
                ),
            )
        } else if pi || up {
            (bn, bs) = (bn + 1, true);
            let w = pick(pi, "timeline pull-in", "enrollment upsize");
            (
                DC::BullishSingleSignal,
                dec!(68),
                format!("{nid} shows a single bullish operational adjustment ({w})."),
            )
        } else if po || dn {
            (rn, brs) = (rn + 1, true);
            let w = pick(po, "timeline push-out", "enrollment downsize");
            (
                DC::BearishSingleSignal,
                dec!(32),
                format!("{nid} shows a single bearish operational adjustment ({w})."),
            )
        } else {
            (
                DC::Neutral,
                NEUTRAL,
                format!("{nid} has no material primary completion or enrollment divergence."),
            )
        };
        sum += sc;
        finds.push(TrialDivergenceFinding {
            nct_id: nid.clone(),
            date_shift_days: sh,
            enrollment_delta: ed,
            enrollment_delta_pct: edp,
            phase_expanded: pe,
            classification: cls,
            rationale: rat,
        });
    }
    let overall = match (bpu, bpd, bpe, bs, brs, mix) {
        (true, true, _, _, _, _)
        | (false, false, true, _, true, _)
        | (false, false, false, true, true, _)
        | (false, false, false, false, false, true) => DC::MixedSignal,
        (true, false, _, _, _, _) => DC::BullishPullInUpsize,
        (false, true, _, _, _, _) => DC::BearishPushOutDownsize,
        (false, false, true, _, false, _) => DC::BullishPhaseExpansion,
        (false, false, false, true, false, _) => DC::BullishSingleSignal,
        (false, false, false, false, true, _) => DC::BearishSingleSignal,
        _ => DC::Neutral,
    };
    PullInUpsizeAssessment {
        overall_classification: overall,
        bullish_divergences: bn,
        bearish_divergences: rn,
        sub_score: clamp_score(sum / Decimal::from(finds.len() as u64)),
        findings: finds,
    }
}

#[must_use]
pub fn evaluate_academic_velocity(
    trials: &[TrialRegistryRecord],
    works: &[AcademicWorkRecord],
    sponsor: &str,
    as_of: NaiveDate,
) -> AcademicVelocityAssessment {
    let (mut cmap, mut iit, ms) = (
        BTreeMap::<&'static str, (u32, u32)>::new(),
        0u32,
        sponsor.trim().to_ascii_lowercase(),
    );
    for t in trials.iter().filter(|t| !inactive_st(t.status.as_deref())) {
        let ts = t.sponsor.trim().to_ascii_lowercase();
        let acad = t.is_investigator_initiated
            || (!ts.is_empty()
                && (ms.is_empty() || ts != ms)
                && (match_tier1_center(&t.sponsor).is_some()
                    || has_pipe(
                        &ts,
                        "university|hospital|cancer center|medical center|institute",
                    )));
        if !acad {
            continue;
        }
        iit += 1;
        for c in std::iter::once(t.sponsor.as_str())
            .chain(t.lead_institutions.iter().map(String::as_str))
            .filter_map(match_tier1_center)
            .collect::<BTreeSet<_>>()
        {
            cmap.entry(c).or_insert((0, 0)).0 += 1;
        }
    }
    let (mut rw, mut pw, cy) = (0u32, 0u32, as_of.year());
    for w in works {
        if w.publication_date
            .map_or(w.publication_year == Some(cy), |d| {
                within_days(as_of, d, 0, 365)
            })
        {
            rw += 1;
        } else if w
            .publication_date
            .map_or(w.publication_year == Some(cy - 1), |d| {
                within_days(as_of, d, 366, 730)
            })
        {
            pw += 1;
        }
        for c in w
            .institutions
            .iter()
            .filter_map(|i| match_tier1_center(i))
            .collect::<BTreeSet<_>>()
        {
            cmap.entry(c).or_insert((0, 0)).1 += 1;
        }
    }
    let vr = (pw > 0).then(|| (Decimal::from(rw) / Decimal::from(pw)).round_dp(2));
    let mut hits: Vec<_> = cmap
        .into_iter()
        .map(|(c, (i, w))| Tier1CenterHit {
            canonical_center: c.into(),
            iit_trial_count: i,
            academic_work_count: w,
        })
        .collect();
    hits.sort_by(|a, b| {
        (b.iit_trial_count + b.academic_work_count)
            .cmp(&(a.iit_trial_count + a.academic_work_count))
            .then_with(|| a.canonical_center.cmp(&b.canonical_center))
    });
    let dc = hits.len() as u32;
    let sub = if iit == 0 && works.is_empty() {
        NEUTRAL
    } else {
        let b = match vr {
            Some(r) if r >= dec!(2) && rw >= 2 => dec!(12),
            Some(r) if r >= dec!(1.25) => dec!(6),
            Some(r) if r <= dec!(0.5) && pw >= 3 => dec!(-10),
            None if rw >= 2 => dec!(8),
            None if rw == 1 => dec!(3),
            _ => Decimal::ZERO,
        };
        clamp_score(
            NEUTRAL + Decimal::from(iit.min(3)) * dec!(8) + Decimal::from(dc.min(4)) * dec!(5) + b,
        )
    };
    AcademicVelocityAssessment {
        iit_trial_count: iit,
        recent_works_12m: rw,
        prior_works_12m: pw,
        velocity_ratio: vr,
        distinct_tier1_centers: dc,
        tier1_hits: hits,
        sub_score: sub,
    }
}

#[must_use]
pub fn evaluate_hiring_buildout(
    posts: &[JobPostingRecord],
    as_of: NaiveDate,
    piv_d: Option<NaiveDate>,
) -> HiringBuildoutAssessment {
    let dt = piv_d.map(|d| (d - as_of).num_days());
    let pre_w = dt.is_some_and(|d| (1..=365).contains(&d));
    let tot = posts.len() as u32;
    if tot == 0 {
        return HiringBuildoutAssessment {
            total_open_roles: 0,
            commercial_launch_roles: 0,
            cmc_manufacturing_roles: 0,
            regulatory_med_affairs_roles: 0,
            rd_roles: 0,
            commercial_cmc_share_pct: Decimal::ZERO,
            recent_90d_commercial_cmc_roles: 0,
            days_to_pivotal_readout: dt,
            is_pre_readout_window: pre_w,
            sub_score: NEUTRAL,
        };
    }
    let (mut cm, mut mc, mut rg, mut rd, mut r90) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for j in posts {
        let launch = match j.category {
            JF::CommercialLaunch => {
                cm += 1;
                true
            }
            JF::CmcManufacturing => {
                mc += 1;
                true
            }
            JF::RegulatoryMedicalAffairs => {
                rg += 1;
                true
            }
            JF::ResearchDevelopment => {
                rd += 1;
                false
            }
            JF::GeneralAdmin => false,
        };
        if launch && j.posted_date.is_some_and(|p| within_days(as_of, p, 0, 90)) {
            r90 += 1;
        }
    }
    let sh = (Decimal::from(cm + mc + rg) * dec!(100) / Decimal::from(tot)).round_dp(2);
    let mut s = NEUTRAL
        + if sh >= dec!(50) {
            dec!(22)
        } else if sh >= dec!(35) {
            dec!(15)
        } else if sh >= dec!(20) {
            dec!(8)
        } else {
            pick(sh < dec!(10) && tot >= 5 && pre_w, dec!(-12), Decimal::ZERO)
        };
    if cm >= 2 && mc >= 1 {
        s += dec!(10);
    }
    s += if r90 >= 5 {
        dec!(10)
    } else {
        pick(r90 >= 2, dec!(5), Decimal::ZERO)
    };
    if pre_w && sh >= dec!(25) {
        s += dec!(8);
    }
    HiringBuildoutAssessment {
        total_open_roles: tot,
        commercial_launch_roles: cm,
        cmc_manufacturing_roles: mc,
        regulatory_med_affairs_roles: rg,
        rd_roles: rd,
        commercial_cmc_share_pct: sh,
        recent_90d_commercial_cmc_roles: r90,
        days_to_pivotal_readout: dt,
        is_pre_readout_window: pre_w,
        sub_score: clamp_score(s),
    }
}

#[must_use]
pub fn evaluate_patent_lockin(
    pats: &[PatentFilingRecord],
    as_of: NaiveDate,
) -> PatentLockInAssessment {
    let tot = pats.len() as u32;
    if tot == 0 {
        return PatentLockInAssessment {
            total_patents_reviewed: 0,
            polymorph_crystalline_count: 0,
            formulation_dosing_count: 0,
            salt_cocrystal_count: 0,
            process_cmc_count: 0,
            recent_24m_cmc_lockin_count: 0,
            sub_score: NEUTRAL,
        };
    }
    let (mut py, mut fm, mut sl, mut pc, mut r24) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for p in pats {
        match p.kind {
            PK::PolymorphCrystalline => py += 1,
            PK::FormulationDosing => fm += 1,
            PK::SaltCocrystal => sl += 1,
            PK::ProcessChemistryCmc => pc += 1,
            _ => {}
        }
        if p.kind.is_late_stage_cmc_lockin()
            && p.filing_date
                .or(p.grant_date)
                .is_some_and(|d| within_days(as_of, d, 0, 730))
        {
            r24 += 1;
        }
    }
    let mut s = NEUTRAL + Decimal::from(sl.min(2)) * dec!(8) + Decimal::from(pc.min(2)) * dec!(6);
    if py > 0 {
        s += dec!(14) + Decimal::from((py - 1).min(2)) * dec!(6);
    }
    if fm > 0 {
        s += dec!(8) + Decimal::from((fm - 1).min(2)) * dec!(4);
    }
    s += if r24 >= 2 {
        dec!(10)
    } else {
        pick(r24 == 1, dec!(6), Decimal::ZERO)
    };
    PatentLockInAssessment {
        total_patents_reviewed: tot,
        polymorph_crystalline_count: py,
        formulation_dosing_count: fm,
        salt_cocrystal_count: sl,
        process_cmc_count: pc,
        recent_24m_cmc_lockin_count: r24,
        sub_score: clamp_score(s),
    }
}

#[must_use]
pub fn evaluate_silent_conviction(inp: &SilentConvictionInput) -> SilentConvictionReport {
    let (ole, div) = (
        evaluate_ole_eap_spawns(&inp.trials, inp.pivotal_readout_date),
        evaluate_pull_in_upsize(&inp.trial_deltas),
    );
    let acad = evaluate_academic_velocity(
        &inp.trials,
        &inp.academic_works,
        &inp.sponsor_name,
        inp.as_of_date,
    );
    let (hire, pat) = (
        evaluate_hiring_buildout(&inp.job_postings, inp.as_of_date, inp.pivotal_readout_date),
        evaluate_patent_lockin(&inp.patents, inp.as_of_date),
    );
    let (w1, w2, w3, w4, w5) = (dec!(0.25), dec!(0.25), dec!(0.20), dec!(0.15), dec!(0.15));
    let mut comp = ole.sub_score * w1
        + div.sub_score * w2
        + hire.sub_score * w3
        + acad.sub_score * w4
        + pat.sub_score * w5;
    let subs = [
        ole.sub_score,
        div.sub_score,
        hire.sub_score,
        acad.sub_score,
        pat.sub_score,
    ];
    let (sb, bp) = (
        subs.iter().filter(|&&s| s >= dec!(70)).count(),
        subs.iter().filter(|&&s| s < dec!(40)).count(),
    );
    if bp == 0 && sb >= 3 {
        comp += pick(sb >= 4, dec!(8), dec!(5));
    }
    if div.overall_classification == DC::BearishPushOutDownsize && ole.pre_readout_spawn_count == 0
    {
        comp -= dec!(8);
    }

    let cs = clamp_score(comp);
    let tier = if cs >= dec!(75) {
        CT::BreakoutBuildout
    } else if cs >= dec!(58) {
        CT::QuietAccumulation
    } else {
        pick(cs >= dec!(38), CT::Neutral, CT::RetrenchmentWarning)
    };
    let card = |cat,
                ti: String,
                su: String,
                sb: Decimal,
                wt: Decimal,
                ev: u32,
                pr: Vec<SignalProvenance>| ConvictionSignalCard {
        category: cat,
        direction: if sb >= dec!(60) {
            SD::Bullish
        } else {
            pick(sb <= dec!(40), SD::Bearish, SD::Neutral)
        },
        title: ti,
        summary: su,
        sub_score: sb,
        weight: wt,
        score_delta: ((sb - NEUTRAL) * wt).round_dp(2),
        evidence_count: ev,
        provenance: pr,
    };
    let ct = |n: &str, d, det: &str| SignalProvenance {
        source: "clinicaltrials.gov".into(),
        reference_id: Some(n.into()),
        url: Some(format!("https://clinicaltrials.gov/study/{n}")),
        observed_date: d,
        detail: det.into(),
    };
    let lt = pat.polymorph_crystalline_count
        + pat.formulation_dosing_count
        + pat.salt_cocrystal_count
        + pat.process_cmc_count;
    let (pre, ext_c) = (ole.pre_readout_spawn_count, ole.total_extension_count);
    let t1 = if pre > 0 {
        format!("{pre} pre-readout OLE/EAP spawn(s) detected")
    } else if ext_c > 0 {
        format!("{ext_c} extension study record(s) (post-readout or undated)")
    } else {
        "No OLE or EAP spawn detected".into()
    };
    let s1 = ole.events.first().map_or_else(
        || {
            "No active open-label extension or expanded access program found in registry inputs."
                .into()
        },
        |e| e.rationale.clone(),
    );
    let p1: Vec<_> = ole
        .events
        .iter()
        .take(5)
        .map(|e| ct(&e.nct_id, e.spawn_date, &e.rationale))
        .collect();

    let s2 = div.findings.first().map_or_else(
        || "No trial amendment deltas provided for timeline/enrollment divergence analysis.".into(),
        |f| f.rationale.clone(),
    );
    let p2: Vec<_> = div
        .findings
        .iter()
        .take(5)
        .map(|f| {
            ct(
                &f.nct_id,
                inp.trial_deltas
                    .iter()
                    .find(|d| d.nct_id == f.nct_id)
                    .and_then(|d| d.amended_date),
                &f.rationale,
            )
        })
        .collect();

    let (itc, t1c, rw, pw) = (
        acad.iit_trial_count,
        acad.distinct_tier1_centers,
        acad.recent_works_12m,
        acad.prior_works_12m,
    );
    let t3 = pick(
        t1c > 0 || itc > 0,
        format!("{itc} IIT(s) & {t1c} Tier-1 center(s) active"),
        "Baseline academic & IIT activity".into(),
    );
    let s3 = format!(
        "{itc} investigator-initiated trial(s), {t1c} Tier-1 center(s), {rw} works in last 12m (vs {pw} prior 12m)."
    );
    let p3: Vec<_> = inp
        .academic_works
        .iter()
        .take(5)
        .map(|w| SignalProvenance {
            source: "openalex".into(),
            reference_id: Some(w.work_id.clone()),
            url: w.source_url.clone(),
            observed_date: w.publication_date,
            detail: w.title.clone(),
        })
        .collect();

    let (hcm, hmc, hrg, htot, hr90, hsh) = (
        hire.commercial_launch_roles,
        hire.cmc_manufacturing_roles,
        hire.regulatory_med_affairs_roles,
        hire.total_open_roles,
        hire.recent_90d_commercial_cmc_roles,
        hire.commercial_cmc_share_pct,
    );
    let t4 = pick(
        htot > 0,
        format!("{hsh}% launch/CMC hiring share ({htot} open roles)"),
        "No ATS job board postings supplied".into(),
    );
    let s4 = format!(
        "{hcm} commercial/launch, {hmc} CMC/manufacturing, {hrg} regulatory/medical affairs out of {htot} total roles ({hr90} posted in last 90d)."
    );
    let p4: Vec<_> = inp
        .job_postings
        .iter()
        .filter(|j| {
            matches!(
                j.category,
                JF::CommercialLaunch | JF::CmcManufacturing | JF::RegulatoryMedicalAffairs
            )
        })
        .take(5)
        .map(|j| SignalProvenance {
            source: j.ats.as_str().into(),
            reference_id: Some(j.external_id.clone()),
            url: j.url.clone(),
            observed_date: j.posted_date,
            detail: format!("{} [{}]", j.title, j.category.as_str()),
        })
        .collect();

    let (ppy, pfm, psl, ppc, pr24) = (
        pat.polymorph_crystalline_count,
        pat.formulation_dosing_count,
        pat.salt_cocrystal_count,
        pat.process_cmc_count,
        pat.recent_24m_cmc_lockin_count,
    );
    let t5 = pick(
        lt > 0,
        format!("{lt} late-stage CMC/polymorph patent signal(s)"),
        "No polymorph or formulation lock-in patents detected".into(),
    );
    let s5 = format!(
        "{ppy} polymorph/crystalline, {pfm} formulation/dosing, {psl} salt/cocrystal, {ppc} process CMC patents ({pr24} in last 24m)."
    );
    let p5: Vec<_> = inp
        .patents
        .iter()
        .filter(|p| p.kind.is_late_stage_cmc_lockin())
        .take(5)
        .map(|p| SignalProvenance {
            source: "uspto_patentsview".into(),
            reference_id: Some(p.patent_number.clone()),
            url: p.url.clone(),
            observed_date: p.filing_date.or(p.grant_date),
            detail: format!("{} [{}]", p.title, p.kind.as_str()),
        })
        .collect();

    let cards = vec![
        card(SC::OleEapSpawn, t1, s1, ole.sub_score, w1, ext_c, p1),
        card(
            SC::PullInUpsizeDivergence,
            div.overall_classification.label().into(),
            s2,
            div.sub_score,
            w2,
            div.findings.len() as u32,
            p2,
        ),
        card(
            SC::AcademicIitVelocity,
            t3,
            s3,
            acad.sub_score,
            w4,
            itc + rw,
            p3,
        ),
        card(
            SC::CommercialCmcHiring,
            t4,
            s4,
            hire.sub_score,
            w3,
            hcm + hmc + hrg,
            p4,
        ),
        card(
            SC::PolymorphFormulationPatent,
            t5,
            s5,
            pat.sub_score,
            w5,
            lt,
            p5,
        ),
    ];
    let (bc, brc) = (
        cards.iter().filter(|c| c.direction == SD::Bullish).count() as u32,
        cards.iter().filter(|c| c.direction == SD::Bearish).count() as u32,
    );
    let (pnm, snm, tlb) = (&inp.program_name, &inp.sponsor_name, tier.label());
    SilentConvictionReport {
        program_name: pnm.clone(),
        sponsor_name: snm.clone(),
        as_of_date: inp.as_of_date,
        conviction_score: cs,
        tier,
        bullish_signal_count: bc,
        bearish_signal_count: brc,
        ole_eap_detection: ole,
        divergence_assessment: div,
        academic_velocity: acad,
        hiring_buildout: hire,
        patent_lockin: pat,
        signal_cards: cards,
        summary: format!(
            "{pnm} ({snm}) scored {cs}/100 ({tlb}) with {bc} bullish and {brc} bearish silent conviction pillar(s)."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_fixtures::ymd as d;

    fn bi() -> SilentConvictionInput {
        SilentConvictionInput {
            program_name: "XYZ-101".into(),
            sponsor_name: "Apex Bio".into(),
            as_of_date: d(2026, 6, 1),
            pivotal_readout_date: Some(d(2026, 12, 15)),
            trials: Vec::new(),
            trial_deltas: Vec::new(),
            academic_works: Vec::new(),
            job_postings: Vec::new(),
            patents: Vec::new(),
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn tr(
        nct: &str,
        tl: &str,
        sp: &str,
        ph: Option<&str>,
        st: &str,
        stp: &str,
        sd: NaiveDate,
        pcd: Option<NaiveDate>,
        enr: Option<u32>,
        iit: bool,
        par: Option<&str>,
    ) -> TrialRegistryRecord {
        TrialRegistryRecord {
            nct_id: nct.into(),
            title: tl.into(),
            sponsor: sp.into(),
            phase: ph.map(Into::into),
            status: Some(st.into()),
            study_type: Some(stp.into()),
            start_date: Some(sd),
            first_posted_date: Some(sd),
            primary_completion_date: pcd,
            enrollment: enr,
            is_investigator_initiated: iit,
            lead_institutions: Vec::new(),
            linked_parent_nct_id: par.map(Into::into),
        }
    }
    fn dl(
        nct: &str,
        pp: &str,
        cp: &str,
        ppd: NaiveDate,
        cpd: NaiveDate,
        pn: u32,
        cn: u32,
    ) -> TrialTrajectoryDelta {
        TrialTrajectoryDelta {
            nct_id: nct.into(),
            title: "Pivotal XYZ-101".into(),
            previous_phase: Some(pp.into()),
            current_phase: Some(cp.into()),
            previous_primary_completion: Some(ppd),
            current_primary_completion: Some(cpd),
            previous_enrollment: Some(pn),
            current_enrollment: Some(cn),
            amended_date: Some(d(2026, 5, 1)),
        }
    }
    fn wk(id: &str, tl: &str, dt: NaiveDate, yr: i32, inst: &str) -> AcademicWorkRecord {
        AcademicWorkRecord {
            work_id: id.into(),
            title: tl.into(),
            publication_date: Some(dt),
            publication_year: Some(yr),
            cited_by_count: 10,
            institutions: vec![inst.into()],
            source_url: None,
            is_clinical_or_translational: true,
        }
    }
    fn jb(id: &str, tl: &str, dp: &str, dt: NaiveDate, cat: JF) -> JobPostingRecord {
        JobPostingRecord {
            external_id: id.into(),
            title: tl.into(),
            department: Some(dp.into()),
            location: None,
            posted_date: Some(dt),
            url: None,
            ats: AtsProvider::Greenhouse,
            category: cat,
        }
    }
    fn pt(num: &str, tl: &str, fl: NaiveDate, k: PK) -> PatentFilingRecord {
        PatentFilingRecord {
            patent_number: num.into(),
            title: tl.into(),
            abstract_text: None,
            assignee: Some("Apex Bio".into()),
            filing_date: Some(fl),
            grant_date: None,
            kind: k,
            url: None,
        }
    }

    #[test]
    fn empty_input_returns_neutral_baseline_50() {
        let r = evaluate_silent_conviction(&bi());
        assert!(
            r.conviction_score == dec!(50.00)
                && r.tier == CT::Neutral
                && r.bullish_signal_count == 0
                && r.bearish_signal_count == 0
                && r.signal_cards.len() == 5
        );
    }

    #[test]
    fn mid_trial_ole_and_eap_spawn_before_readout_scores_high() {
        let trials = vec![
            tr(
                "NCT05000001",
                "Phase 3 Pivotal Study of XYZ-101",
                "Apex Bio",
                Some("PHASE3"),
                "ACTIVE_NOT_RECRUITING",
                "INTERVENTIONAL",
                d(2024, 1, 10),
                Some(d(2026, 12, 15)),
                Some(320),
                false,
                None,
            ),
            tr(
                "NCT06000002",
                "Open-Label Extension Study of XYZ-101",
                "Apex Bio",
                Some("PHASE3"),
                "RECRUITING",
                "INTERVENTIONAL",
                d(2026, 3, 1),
                Some(d(2028, 12, 1)),
                Some(250),
                false,
                Some("NCT05000001"),
            ),
            tr(
                "NCT06000003",
                "Expanded Access Program for XYZ-101",
                "Apex Bio",
                None,
                "AVAILABLE",
                "EXPANDED_ACCESS",
                d(2026, 4, 1),
                None,
                None,
                false,
                Some("NCT05000001"),
            ),
        ];
        let a = evaluate_ole_eap_spawns(&trials, Some(d(2026, 12, 15)));
        assert!(
            a.spawn_detected
                && a.events[0].days_before_readout.unwrap() > 200
                && a.pre_readout_spawn_count == 2
                && a.sub_score == dec!(100.00)
        );
    }

    #[test]
    fn pull_in_upsize_vs_push_out_downsize_divergence() {
        let bull = evaluate_pull_in_upsize(&[dl(
            "NCT05000001",
            "PHASE2",
            "PHASE2/PHASE3",
            d(2027, 3, 1),
            d(2026, 10, 1),
            120,
            180,
        )]);
        assert!(
            bull.overall_classification == DC::BullishPullInUpsize
                && bull.findings[0].phase_expanded
                && bull.findings[0].enrollment_delta_pct == Some(dec!(50.00))
                && bull.sub_score >= dec!(92)
        );
        let bear = evaluate_pull_in_upsize(&[dl(
            "NCT05000099",
            "PHASE3",
            "PHASE3",
            d(2026, 6, 1),
            d(2027, 1, 1),
            200,
            120,
        )]);
        assert!(
            bear.overall_classification == DC::BearishPushOutDownsize && bear.sub_score <= dec!(14)
        );
    }

    #[test]
    fn academic_iit_and_tier1_center_velocity_scoring() {
        let trials = vec![TrialRegistryRecord {
            lead_institutions: vec!["Memorial Sloan Kettering Cancer Center".into()],
            ..tr(
                "NCT07000010",
                "Investigator Study of XYZ-101 in Refractory AML",
                "M.D. Anderson Cancer Center",
                Some("PHASE2"),
                "RECRUITING",
                "INTERVENTIONAL",
                d(2025, 11, 1),
                Some(d(2027, 6, 1)),
                Some(45),
                true,
                None,
            )
        }];
        let works = vec![
            wk(
                "W1",
                "Translational Biomarkers of XYZ-101",
                d(2026, 4, 10),
                2026,
                "Dana-Farber Cancer Institute",
            ),
            wk(
                "W2",
                "Phase 1b Correlates of XYZ-101",
                d(2026, 2, 1),
                2026,
                "Mayo Clinic",
            ),
            wk(
                "W0",
                "Preclinical Mechanism of XYZ-101",
                d(2025, 1, 15),
                2025,
                "Stanford University",
            ),
        ];
        let v = evaluate_academic_velocity(&trials, &works, "Apex Bio", d(2026, 6, 1));
        assert!(
            v.iit_trial_count == 1
                && v.recent_works_12m == 2
                && v.prior_works_12m == 1
                && v.velocity_ratio == Some(dec!(2.00))
                && v.distinct_tier1_centers == 5
                && v.sub_score >= dec!(85)
        );
    }

    #[test]
    fn commercial_cmc_hiring_buildout_and_classifiers() {
        for (t, dp, exp) in [
            (
                "VP, Market Access & Pricing",
                Some("Commercial"),
                JF::CommercialLaunch,
            ),
            (
                "Director, Drug Product CMC",
                Some("Technical Operations"),
                JF::CmcManufacturing,
            ),
            (
                "Senior Medical Science Liaison - Oncology",
                None,
                JF::RegulatoryMedicalAffairs,
            ),
            (
                "Principal Scientist, Immunology",
                Some("Discovery"),
                JF::ResearchDevelopment,
            ),
        ] {
            assert_eq!(classify_job_function(t, dp), exp);
        }
        let posts = vec![
            jb(
                "1",
                "VP, Commercial Launch Strategy",
                "Commercial",
                d(2026, 5, 10),
                JF::CommercialLaunch,
            ),
            jb(
                "2",
                "Director, Market Access & Payer Strategy",
                "Commercial",
                d(2026, 5, 12),
                JF::CommercialLaunch,
            ),
            jb(
                "3",
                "Senior Manager, GMP Manufacturing & CMC",
                "Tech Ops",
                d(2026, 5, 15),
                JF::CmcManufacturing,
            ),
            jb(
                "4",
                "Medical Science Liaison",
                "Medical Affairs",
                d(2026, 5, 18),
                JF::RegulatoryMedicalAffairs,
            ),
            jb(
                "5",
                "Research Scientist",
                "R&D",
                d(2026, 5, 1),
                JF::ResearchDevelopment,
            ),
        ];
        let a = evaluate_hiring_buildout(&posts, d(2026, 6, 1), Some(d(2026, 12, 15)));
        assert!(
            a.commercial_cmc_share_pct == dec!(80.00)
                && a.is_pre_readout_window
                && a.recent_90d_commercial_cmc_roles == 4
                && a.sub_score >= dec!(90)
        );
    }

    #[test]
    fn patent_lockin_classifier_and_scoring() {
        let cp = |t| classify_patent_signal(t, None);
        assert_eq!(
            cp("Crystalline Form A of XYZ-101 and XRPD Characterization"),
            PK::PolymorphCrystalline
        );
        assert_eq!(
            cp("Oral Tablet Formulation and Dosing Regimen of XYZ-101"),
            PK::FormulationDosing
        );
        assert_eq!(
            cp("Mesylate Salt and Co-Crystal of XYZ-101"),
            PK::SaltCocrystal
        );
        let pats = vec![
            PatentFilingRecord {
                grant_date: Some(d(2026, 3, 1)),
                ..pt(
                    "US12000111B2",
                    "Crystalline Form A of XYZ-101",
                    d(2025, 8, 10),
                    PK::PolymorphCrystalline,
                )
            },
            pt(
                "US12000222B2",
                "Extended-Release Oral Tablet Formulation of XYZ-101",
                d(2025, 11, 20),
                PK::FormulationDosing,
            ),
        ];
        let a = evaluate_patent_lockin(&pats, d(2026, 6, 1));
        assert!(
            a.polymorph_crystalline_count == 1
                && a.formulation_dosing_count == 1
                && a.recent_24m_cmc_lockin_count == 2
                && a.sub_score == dec!(82.00)
        );
    }

    #[test]
    fn composite_breakout_buildout_vs_retrenchment_warning() {
        let mut bull = bi();
        bull.trials.push(tr(
            "NCT06000002",
            "Open-Label Extension Study of XYZ-101",
            "Apex Bio",
            Some("PHASE3"),
            "RECRUITING",
            "INTERVENTIONAL",
            d(2026, 3, 1),
            Some(d(2028, 12, 1)),
            Some(250),
            false,
            None,
        ));
        bull.trial_deltas.push(dl(
            "NCT05000001",
            "PHASE2",
            "PHASE2/PHASE3",
            d(2027, 4, 1),
            d(2026, 12, 15),
            150,
            220,
        ));
        bull.job_postings = vec![
            jb(
                "j1",
                "VP Commercial",
                "Commercial",
                d(2026, 5, 1),
                JF::CommercialLaunch,
            ),
            jb(
                "j2",
                "Market Access Director",
                "Commercial",
                d(2026, 5, 5),
                JF::CommercialLaunch,
            ),
            jb(
                "j3",
                "Director CMC Manufacturing",
                "CMC",
                d(2026, 5, 10),
                JF::CmcManufacturing,
            ),
        ];
        bull.patents.push(pt(
            "US12123456B2",
            "Crystalline Polymorph Form I of XYZ-101",
            d(2025, 10, 1),
            PK::PolymorphCrystalline,
        ));
        let br = evaluate_silent_conviction(&bull);
        assert!(
            br.tier == CT::BreakoutBuildout
                && br.conviction_score >= dec!(80)
                && br.bullish_signal_count >= 4
        );

        let mut bear = bi();
        bear.trial_deltas.push(dl(
            "NCT05000099",
            "PHASE3",
            "PHASE3",
            d(2026, 7, 1),
            d(2027, 3, 1),
            250,
            150,
        ));
        let b_rep = evaluate_silent_conviction(&bear);
        assert!(
            b_rep.tier == CT::RetrenchmentWarning
                && b_rep.bearish_signal_count == 1
                && b_rep.conviction_score < dec!(38)
        );
    }

    #[test]
    fn terminated_ole_is_ignored_and_mixed_divergence_is_classified() {
        let ole = evaluate_ole_eap_spawns(
            &[tr(
                "NCT06999999",
                "Open-Label Extension Study of XYZ-101",
                "Apex Bio",
                Some("PHASE3"),
                "TERMINATED",
                "INTERVENTIONAL",
                d(2026, 1, 1),
                Some(d(2028, 1, 1)),
                Some(100),
                false,
                None,
            )],
            Some(d(2026, 12, 15)),
        );
        assert!(!ole.spawn_detected && ole.sub_score == dec!(50));
        let mixed = evaluate_pull_in_upsize(&[dl(
            "NCT05000055",
            "PHASE3",
            "PHASE3",
            d(2026, 6, 1),
            d(2026, 10, 1),
            100,
            160,
        )]);
        assert!(mixed.overall_classification == DC::MixedSignal && mixed.sub_score == dec!(48.00));
    }
}
