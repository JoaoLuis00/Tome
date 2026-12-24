use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::{Decimal, dec};

use crate::domain::research::{
    EndpointHardness::{self, *},
    StopReasonCategory::{self, *},
    TrialAmendmentKind::*,
    TrialAmendmentSeverity::{Critical as ACrit, Info as AInfo, Warning as AWarn},
    *,
};
use crate::engine::math::{has_pipe, has_word_pipe, pick, score_to_grade};
use crate::ids::TrialRevisionId;

pub fn classify_endpoint_hardness(outcomes: &[TrialOutcome], phase: &str) -> EndpointHardness {
    if outcomes.is_empty() {
        return Unknown;
    }
    let raw = outcomes
        .iter()
        .map(|o| format!("{} {}", o.measure, o.description.as_deref().unwrap_or("")))
        .collect::<Vec<_>>()
        .join(" | ");
    let low = raw.to_ascii_lowercase();
    const RULES: &[(&str, &str, EndpointHardness)] = &[
        (
            "overall survival|all-cause mortality|cardiovascular death|major adverse cardiovascular|hospitalization|clinical remission|complete remission|disease-free survival|event-free survival|relapse-free survival|metastasis-free survival|disability progression|clinical cure|exacerbation rate|annualized relapse rate|seizure frequency|pain score|six-minute walk|6-minute walk",
            "mace|nyha|6mwd|edss|cdr-sb|adas-cog|updrs|alsfrs",
            HardClinical,
        ),
        (
            "progression-free survival|progression free survival|objective response rate|overall response rate|complete response|pathological complete response|pathologic complete response|ldl cholesterol|systolic blood pressure|pasi 75|pasi 90|mayo score|nash resolution|mash resolution|fibrosis improvement|body weight|weight loss|viral load|sustained virologic|minimal residual disease|proteinuria",
            "orr|pfs|hba1c|ldl-c|fev1|fvc|acr20|acr50|pasi75|pasi90|easi-75|easi75|iga|svr12|mrd|egfr",
            ValidatedSurrogate,
        ),
        (
            "adverse event|dose-limiting toxicit|dose limiting toxicit|maximum tolerated dose|recommended phase 2 dose|safety|tolerability|pharmacokinetic|half-life",
            "dlt|dlts|mtd|rp2d|cmax|auc|t1/2|teae|teaes|sae|saes",
            SafetyPk,
        ),
        (
            "biomarker|pharmacodynamic|target engagement|cytokine|expression|methylation|immunogenicity|antibody titer|exploratory|imaging",
            "pet|mri|rt-pcr|qpcr|pcr",
            ExploratoryBiomarker,
        ),
    ];
    for &(ph, w, h) in RULES {
        if has_pipe(&low, ph)
            || has_word_pipe(&low, w)
            || (h == ValidatedSurrogate && has_word_pipe(&raw, "pCR"))
        {
            return h;
        }
    }
    let pu = phase.to_ascii_uppercase();
    pick(
        has_pipe(&pu, "PHASE 1|PHASE1") && !has_pipe(&pu, "PHASE 2|PHASE2|PHASE 3|PHASE3"),
        SafetyPk,
        Unknown,
    )
}

fn phase_tier(phase: &str) -> u8 {
    let u = phase.to_ascii_uppercase();
    if has_pipe(&u, "PHASE 3|PHASE3") {
        3
    } else if has_pipe(&u, "PHASE 2|PHASE2") {
        2
    } else if has_pipe(&u, "PHASE 1|PHASE1") {
        1
    } else {
        pick(has_pipe(&u, "PHASE 4|PHASE4"), 4, 0)
    }
}

pub fn score_trial_design(trial: &ClinicalTrial) -> Option<TrialRigorScore> {
    let proto = trial.protocol.as_ref()?;
    let tier = phase_tier(&trial.phase);
    let (mut flags, mut dims) = (Vec::new(), Vec::with_capacity(5));
    let mut dim = |k: &str, l: &str, s: Decimal, m: Decimal, d: String| {
        dims.push(TrialRigorDimension {
            key: k.into(),
            label: l.into(),
            score: s,
            max_score: m,
            detail: d,
        })
    };

    let (alloc, model) = (
        proto
            .allocation
            .as_deref()
            .unwrap_or("")
            .to_ascii_uppercase(),
        proto
            .intervention_model
            .as_deref()
            .unwrap_or("")
            .to_ascii_uppercase(),
    );
    let has_c = proto.arm_groups.iter().any(|a| {
        has_pipe(
            &a.arm_type.as_deref().unwrap_or("").to_ascii_uppercase(),
            "PLACEBO|ACTIVE_COMPARATOR|SHAM",
        )
    });
    let (s_arm, rand) = (
        model.contains("SINGLE_GROUP") || proto.arm_groups.len() == 1,
        alloc == "RANDOMIZED",
    );
    let ph_s = &trial.phase;
    let (rs, rd) = if rand && has_c {
        (dec!(25), "Randomized with placebo/active comparator")
    } else if rand && !s_arm {
        (
            dec!(18),
            "Randomized multi-arm (no explicit placebo/SOC arm)",
        )
    } else if !s_arm && has_c {
        (dec!(12), "Non-randomized with comparator arm")
    } else if s_arm {
        if tier >= 2 {
            flags.push(format!("Single-arm {ph_s} study"));
        }
        (
            pick(tier == 1, dec!(10), dec!(4)),
            "Single-arm / uncontrolled design",
        )
    } else {
        (dec!(8), "Allocation / comparator not specified")
    };
    dim(
        "randomization_control",
        "Randomization & Control",
        rs,
        dec!(25),
        rd.into(),
    );

    let mask = proto.masking.as_deref().unwrap_or("").to_ascii_uppercase();
    let (ms, md) = match mask.as_str() {
        "QUADRUPLE" | "TRIPLE" | "DOUBLE" => {
            let lo = mask.to_ascii_lowercase();
            let mut ch = lo.chars();
            let tc = ch.next().map_or_else(String::new, |f| {
                f.to_uppercase().collect::<String>() + ch.as_str()
            });
            (dec!(20), format!("{tc} blinding"))
        }
        "SINGLE" => (dec!(10), "Single-blind".into()),
        "NONE" => {
            if tier >= 3 {
                flags.push("Open-label Phase 3 trial".into());
            } else if tier == 2 {
                flags.push("Open-label Phase 2 trial".into());
            }
            (
                pick(tier == 1, dec!(8), dec!(3)),
                "Open-label (no masking)".into(),
            )
        }
        _ => (dec!(6), "Masking not reported".into()),
    };
    dim("masking", "Masking / Blinding", ms, dec!(20), md);

    let (ep_h, ep_ov) = trial.endpoint_hardness_override.map_or_else(
        || {
            (
                classify_endpoint_hardness(&proto.primary_outcomes, ph_s),
                false,
            )
        },
        |o| (o, true),
    );
    let (es, ed) = if proto.primary_outcomes.is_empty() && !ep_ov {
        flags.push("No primary outcomes listed".into());
        (dec!(0), "No primary outcome measures recorded")
    } else {
        match ep_h {
            HardClinical => (dec!(25), "Hard clinical outcome endpoint"),
            ValidatedSurrogate => (dec!(18), "Validated surrogate clinical endpoint"),
            SafetyPk if tier >= 2 => {
                flags.push(format!("Safety/PK primary endpoint in {ph_s}"));
                (dec!(8), "Safety/PK primary endpoint in efficacy phase")
            }
            SafetyPk => (dec!(16), "Safety/PK primary endpoint (Phase 1 appropriate)"),
            ExploratoryBiomarker => {
                if tier >= 2 {
                    flags.push("Exploratory biomarker primary endpoint".into());
                }
                (dec!(8), "Exploratory / biomarker primary endpoint")
            }
            Unknown => (dec!(10), "Unclassified primary endpoint"),
        }
    };
    dim(
        "endpoint_hardness",
        "Primary Endpoint",
        es,
        dec!(25),
        ed.into(),
    );

    let (ns, nd) = match trial.enrollment.filter(|&n| n > 0) {
        Some(n) => {
            let (full, good, mok) = match tier {
                3 | 4 => (300, 150, 80),
                2 => (120, 60, 30),
                1 => (40, 20, 10),
                _ => (100, 50, 20),
            };
            let suf = proto
                .enrollment_type
                .as_deref()
                .map_or_else(String::new, |t| format!(" ({})", t.to_ascii_lowercase()));
            if n >= full {
                (dec!(20), format!("N = {n}{suf} — strong for phase"))
            } else if n >= good {
                (dec!(14), format!("N = {n}{suf} — adequate for phase"))
            } else if n >= mok {
                if tier >= 3 {
                    flags.push(format!("Small Phase 3 sample size (N = {n})"));
                }
                (dec!(8), format!("N = {n}{suf} — modest for phase"))
            } else {
                if tier >= 2 {
                    flags.push(format!("Small sample size for {ph_s} (N = {n})"));
                }
                (dec!(3), format!("N = {n}{suf} — very small cohort"))
            }
        }
        None => (dec!(0), "Enrollment not reported".into()),
    };
    dim("sample_size", "Sample Size", ns, dec!(20), nd);

    let cc = proto.countries.len();
    let fmt_s = |s| {
        let w = pick(s == 1, "site", "sites");
        match cc {
            0 => format!("{s} {w}"),
            1 => format!("{s} {w} in 1 country"),
            n => format!("{s} {w} across {n} countries"),
        }
    };
    let (ss, sd) = match proto.site_count {
        Some(s) if s >= 20 => (dec!(10), fmt_s(s)),
        Some(s) if s >= 5 => (dec!(7), fmt_s(s)),
        Some(s) if s >= 2 => (dec!(4), fmt_s(s)),
        Some(1) => {
            if tier >= 2 {
                flags.push("Single-center trial".into());
            }
            (dec!(1), "Single-center study".into())
        }
        _ => (dec!(3), "Site footprint not reported".into()),
    };
    dim("site_breadth", "Multi-Center Breadth", ss, dec!(10), sd);

    let ost = &trial.overall_status;
    if matches!(
        ost.trim().to_ascii_uppercase().as_str(),
        "TERMINATED" | "SUSPENDED" | "WITHDRAWN"
    ) {
        flags.push(format!("Trial status: {ost}"));
    }
    let total: Decimal = dims.iter().map(|d| d.score).sum();
    Some(TrialRigorScore {
        total,
        grade: score_to_grade(total),
        endpoint_hardness: ep_h,
        endpoint_hardness_is_override: ep_ov,
        flags,
        dimensions: dims,
    })
}

fn norm_ws_lo(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn diff_trial_protocol(ex: &ClinicalTrial, fr: &ClinicalTrialSearchHit) -> TrialDiff {
    let (os, ns) = (ex.overall_status.trim(), fr.overall_status.trim());
    let st_chg = !os.is_empty() && !ns.is_empty() && !os.eq_ignore_ascii_case(ns);
    let pcd_chg = ex.primary_completion_date.is_some()
        && ex.primary_completion_date != fr.primary_completion_date;
    let mut ams = Vec::new();
    let mut push = |k, f: &str, ov, nv, sv, sm: String| {
        ams.push(TrialAmendment {
            kind: k,
            field: f.into(),
            old_value: ov,
            new_value: nv,
            severity: sv,
            summary: sm,
        })
    };

    if st_chg {
        let sv = pick(
            matches!(
                ns.to_ascii_uppercase().as_str(),
                "TERMINATED" | "SUSPENDED" | "WITHDRAWN"
            ),
            ACrit,
            AWarn,
        );
        push(
            StatusChanged,
            "overall_status",
            Some(os.into()),
            Some(ns.into()),
            sv,
            format!("Status: {os} -> {ns}"),
        );
    }
    if pcd_chg {
        let (o, n) = (
            ex.primary_completion_date.map(|d| d.to_string()),
            fr.primary_completion_date.map(|d| d.to_string()),
        );
        let sm = format!(
            "Primary completion: {} -> {}",
            o.as_deref().unwrap_or("none"),
            n.as_deref().unwrap_or("none")
        );
        push(
            PrimaryCompletionChanged,
            "primary_completion_date",
            o,
            n,
            AWarn,
            sm,
        );
    }
    if let (Some(on), Some(nn)) = (ex.enrollment.filter(|&n| n > 0), fr.enrollment)
        && nn != on
    {
        let d = i128::from(nn) - i128::from(on);
        let pct = (d.abs() * 100) / i128::from(on);
        if pct >= 15 || (on < 60 && d.abs() >= 10) {
            let (sv, sg, dp) = (
                pick(d < 0 && pct >= 15, ACrit, AWarn),
                pick(d > 0, "+", ""),
                (d * 100) / i128::from(on),
            );
            push(
                EnrollmentChanged,
                "enrollment",
                Some(on.to_string()),
                Some(nn.to_string()),
                sv,
                format!("Enrollment: {on} -> {nn} ({sg}{dp}%)"),
            );
        }
    }
    if let (Some(op), Some(np)) = (&ex.protocol, &fr.protocol) {
        let tier = phase_tier(&ex.phase);
        let wc = pick(tier >= 2, ACrit, AWarn);
        let nm = |o: &[TrialOutcome]| {
            o.iter()
                .map(|x| norm_ws_lo(&x.measure))
                .filter(|s| !s.is_empty())
                .collect::<BTreeSet<_>>()
        };
        let ntf = |o: &[TrialOutcome]| {
            o.iter()
                .filter_map(|x| {
                    let tf = norm_ws_lo(x.time_frame.as_deref()?);
                    (!tf.is_empty()).then(|| format!("{}|{tf}", norm_ws_lo(&x.measure)))
                })
                .collect::<BTreeSet<_>>()
        };
        let (om, nmm) = (nm(&op.primary_outcomes), nm(&np.primary_outcomes));
        if !om.is_empty() && !nmm.is_empty() && om != nmm {
            let j = |o: &[TrialOutcome]| {
                o.iter()
                    .map(|x| x.measure.trim())
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            let (ol, nl) = (op.primary_outcomes.len(), np.primary_outcomes.len());
            push(
                PrimaryEndpointChanged,
                "primary_outcomes",
                Some(j(&op.primary_outcomes)),
                Some(j(&np.primary_outcomes)),
                wc,
                format!("Primary endpoint(s) amended ({ol} -> {nl} measures)"),
            );
        } else {
            let (otf, ntff) = (ntf(&op.primary_outcomes), ntf(&np.primary_outcomes));
            if !otf.is_empty() && !ntff.is_empty() && otf != ntff {
                let jt = |o: &[TrialOutcome]| {
                    o.iter()
                        .filter_map(|x| x.time_frame.as_deref().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("; ")
                };
                let (ot, nt) = (jt(&op.primary_outcomes), jt(&np.primary_outcomes));
                let sm = format!("Primary outcome timeframe amended: {ot} -> {nt}");
                push(
                    OutcomeTimeframeChanged,
                    "primary_outcomes.time_frame",
                    Some(ot),
                    Some(nt),
                    wc,
                    sm,
                );
            }
        }
        let nsig = |o: &[TrialOutcome]| {
            o.iter()
                .map(|x| {
                    format!(
                        "{}|{}",
                        norm_ws_lo(&x.measure),
                        norm_ws_lo(x.time_frame.as_deref().unwrap_or(""))
                    )
                })
                .filter(|s| s != "|")
                .collect::<BTreeSet<_>>()
        };
        if !nsig(&op.secondary_outcomes).is_empty()
            && !nsig(&np.secondary_outcomes).is_empty()
            && nsig(&op.secondary_outcomes) != nsig(&np.secondary_outcomes)
        {
            let (ol, nl, sv) = (
                op.secondary_outcomes.len(),
                np.secondary_outcomes.len(),
                pick(tier >= 3, AWarn, AInfo),
            );
            push(
                SecondaryOutcomeChanged,
                "secondary_outcomes",
                Some(format!("{ol} outcomes")),
                Some(format!("{nl} outcomes")),
                sv,
                format!("Secondary outcomes amended ({ol} -> {nl} measures)"),
            );
        }
        let nopt = |v: Option<&str>| v.map(norm_ws_lo).filter(|s| !s.is_empty());
        if let (Some(oe), Some(ne)) = (
            nopt(op.eligibility_criteria.as_deref()),
            nopt(np.eligibility_criteria.as_deref()),
        ) && oe != ne
        {
            let (ol, nl) = (oe.len(), ne.len());
            let dp = (ol.abs_diff(nl) * 100) / ol.max(1);
            let sv = pick(tier >= 2 && dp >= 15, ACrit, AWarn);
            push(
                EligibilityChanged,
                "eligibility_criteria",
                Some(format!("{ol} chars")),
                Some(format!("{nl} chars")),
                sv,
                format!("Eligibility criteria amended ({ol} -> {nl} chars)"),
            );
        }
        let sh = op
            .site_count
            .zip(np.site_count)
            .and_then(|(o, n)| {
                (o >= 4 && n < o)
                    .then(|| ((o - n) * 100) / o)
                    .filter(|&p| p >= 25)
                    .map(|p| (o, n, p, "sites", "site_count"))
            })
            .or_else(|| {
                (op.countries.len() >= 4 && np.countries.len() < op.countries.len())
                    .then(|| {
                        let (o, n) = (op.countries.len() as i64, np.countries.len() as i64);
                        (o, n, ((o - n) * 100) / o, "countries", "countries")
                    })
                    .filter(|x| x.2 >= 25)
            });
        if let Some((oc, nc, dp, unit, fld)) = sh {
            let sv = pick(dp >= 40, ACrit, AWarn);
            push(
                SiteFootprintShrunk,
                fld,
                Some(oc.to_string()),
                Some(nc.to_string()),
                sv,
                format!("Trial footprint shrunk: {oc} -> {nc} {unit} (-{dp}%)"),
            );
        }
        let asig = |a: &[TrialArmGroup]| {
            a.iter()
                .map(|x| {
                    format!(
                        "{}|{}",
                        x.arm_type
                            .as_deref()
                            .unwrap_or("")
                            .trim()
                            .to_ascii_lowercase(),
                        norm_ws_lo(&x.label)
                    )
                })
                .filter(|s| s != "|")
                .collect::<BTreeSet<_>>()
        };
        let (oa, na) = (asig(&op.arm_groups), asig(&np.arm_groups));
        if !oa.is_empty() && !na.is_empty() && oa != na {
            let (ol, nl) = (op.arm_groups.len(), np.arm_groups.len());
            push(
                ArmsChanged,
                "arm_groups",
                Some(format!("{ol} arms")),
                Some(format!("{nl} arms")),
                AWarn,
                format!("Study arms amended ({ol} -> {nl} arms)"),
            );
        }
        if !op.has_results && np.has_results {
            push(
                ResultsPosted,
                "has_results",
                Some("false".into()),
                Some("true".into()),
                AWarn,
                "Results posted on ClinicalTrials.gov".into(),
            );
        }
        let (ow, nw) = (
            nopt(op.why_stopped.as_deref()),
            nopt(np.why_stopped.as_deref()),
        );
        if nw.is_some() && ow != nw {
            let sm = format!("Stop reason: {}", np.why_stopped.as_deref().unwrap_or(""));
            push(
                WhyStoppedAdded,
                "why_stopped",
                op.why_stopped.clone(),
                np.why_stopped.clone(),
                ACrit,
                sm,
            );
        }
    }
    TrialDiff {
        trial_id: ex.id,
        nct_id: ex.nct_id.clone(),
        status_changed: st_chg,
        old_status: st_chg.then(|| os.into()),
        new_status: ns.into(),
        primary_completion_changed: pcd_chg,
        old_primary_completion_date: pcd_chg.then_some(ex.primary_completion_date).flatten(),
        new_primary_completion_date: fr.primary_completion_date,
        amendments: ams,
    }
}

pub fn apply_trial_hit(
    ex: &ClinicalTrial,
    hit: &ClinicalTrialSearchHit,
    now: DateTime<Utc>,
) -> (ClinicalTrial, TrialDiff, Option<TrialRevision>) {
    let diff = diff_trial_protocol(ex, hit);
    let mut nx = ex.clone();
    if diff.status_changed {
        nx.prev_status = Some(ex.overall_status.trim().into());
    }
    if diff.primary_completion_changed {
        nx.prev_primary_completion_date = ex.primary_completion_date;
    }
    (
        nx.brief_title,
        nx.phase,
        nx.conditions,
        nx.interventions,
        nx.enrollment,
    ) = (
        hit.brief_title.clone(),
        hit.phase.clone(),
        hit.conditions.clone(),
        hit.interventions.clone(),
        hit.enrollment,
    );
    if !hit.overall_status.trim().is_empty() {
        nx.overall_status = hit.overall_status.trim().into();
    }
    (
        nx.primary_completion_date,
        nx.primary_completion_precision,
        nx.completion_date,
    ) = (
        hit.primary_completion_date,
        hit.primary_completion_precision,
        hit.completion_date,
    );
    if let Some(proto) = &hit.protocol {
        nx.protocol = Some(proto.clone());
    }
    (nx.last_synced_at, nx.updated_at) = (Some(now), now);
    let rev = (diff.has_changes() && !diff.amendments.is_empty()).then(|| TrialRevision {
        id: TrialRevisionId::new(),
        trial_id: ex.id,
        nct_id: ex.nct_id.clone(),
        detected_at: now,
        summary: diff
            .amendments
            .iter()
            .map(|a| a.summary.as_str())
            .collect::<Vec<_>>()
            .join("; "),
        amendments: diff.amendments.clone(),
    });
    (nx, diff, rev)
}

pub fn classify_stop_reason(why: Option<&str>) -> StopReasonCategory {
    let Some(raw) = why.map(norm_ws_lo).filter(|s| !s.is_empty()) else {
        return Other;
    };
    const NEG: &str = "not related to safety or efficacy|not due to safety or efficacy|unrelated to safety or efficacy|no safety or efficacy|not related to efficacy or safety|not due to efficacy or safety|unrelated to efficacy or safety|no efficacy or safety|not related to safety|unrelated to safety|not due to safety|not for safety|not safety-related|not safety related|not a safety|non-safety|without safety|no safety|no toxicity|not related to efficacy|unrelated to efficacy|not due to efficacy|not for efficacy";
    let cl = NEG.split('|').fold(raw, |s, n| s.replace(n, " "));
    const RULES: &[(&str, &str, StopReasonCategory)] = &[
        (
            "safety|toxicit|adverse|clinical hold|fda hold|dsmb|dsmc|hepatotox|cardiotox|mortality|death|side effect|tolerab|benefit-risk|risk-benefit",
            "",
            SafetyToxicity,
        ),
        (
            "futility|lack of efficacy|efficacy|primary endpoint|did not meet|failed to meet|no clinical benefit|interim analysis|insufficient activity|not effective",
            "",
            EfficacyFutility,
        ),
        (
            "enrollment|accrual|recruitment|slow|covid|pandemic|feasibility|investigator|supply|manufacturing",
            "site|sites",
            EnrollmentOperational,
        ),
        (
            "business|strategic|funding|financial|sponsor decision|priorit|pipeline|commercial|portfolio|terminated by sponsor|administrative",
            "",
            BusinessStrategic,
        ),
    ];
    RULES
        .iter()
        .find(|&&(p, w, _)| has_pipe(&cl, p) || (!w.is_empty() && has_word_pipe(&cl, w)))
        .map_or(Other, |x| x.2)
}

pub fn summarize_landscape(
    query: LandscapeQuery,
    hits: Vec<ClinicalTrialSearchHit>,
) -> ProgramLandscapeResponse {
    let (mut act, mut grav, mut comp) = (Vec::new(), Vec::new(), Vec::new());
    let (mut ind_c, mut res_c, mut early) = (0usize, 0usize, None::<NaiveDate>);
    let (mut ph_c, mut st_c) = (
        BTreeMap::<String, usize>::new(),
        BTreeMap::<u8, (StopReasonCategory, usize)>::new(),
    );
    for h in hits {
        *ph_c
            .entry(pick(h.phase.trim().is_empty(), "N/A", h.phase.trim()).into())
            .or_insert(0) += 1;
        if let Some(p) = &h.protocol {
            ind_c += usize::from(
                p.sponsor_class
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case("INDUSTRY")),
            );
            res_c += usize::from(p.has_results);
        }
        match h.overall_status.trim().to_ascii_uppercase().as_str() {
            "RECRUITING"
            | "ACTIVE_NOT_RECRUITING"
            | "NOT_YET_RECRUITING"
            | "ENROLLING_BY_INVITATION" => {
                if let Some(d) = h.primary_completion_date {
                    early = Some(early.map_or(d, |c| c.min(d)));
                }
                act.push(h);
            }
            "TERMINATED" | "SUSPENDED" | "WITHDRAWN" => {
                let cat = classify_stop_reason(
                    h.protocol.as_ref().and_then(|p| p.why_stopped.as_deref()),
                );
                let ord = match cat {
                    EfficacyFutility => 0,
                    SafetyToxicity => 1,
                    EnrollmentOperational => 2,
                    BusinessStrategic => 3,
                    Other => 4,
                };
                st_c.entry(ord)
                    .and_modify(|(_, c)| *c += 1)
                    .or_insert((cat, 1));
                grav.push(h);
            }
            _ => comp.push(h),
        }
    }
    act.sort_by_key(|h| h.primary_completion_date.unwrap_or(NaiveDate::MAX));
    let summary = LandscapeSummary {
        total_hits: act.len() + grav.len() + comp.len(),
        active_count: act.len(),
        completed_count: comp.len(),
        graveyard_count: grav.len(),
        industry_count: ind_c,
        with_results_count: res_c,
        earliest_active_completion: early,
        by_phase: ph_c
            .into_iter()
            .map(|(phase, count)| PhaseCount { phase, count })
            .collect(),
        stop_reasons: st_c
            .into_values()
            .map(|(category, count)| StopReasonCount {
                category,
                label: category.label().into(),
                count,
            })
            .collect(),
    };
    ProgramLandscapeResponse {
        query,
        summary,
        active_rivals: act,
        graveyard: grav,
        completed: comp,
    }
}

pub fn compute_lead_trial_rigor(trials: &[ClinicalTrial]) -> Option<TrialRigorScore> {
    let pick_fn = |inc: bool| {
        trials
            .iter()
            .filter(|t| {
                let s = t.overall_status.trim().to_ascii_uppercase();
                s != "WITHDRAWN" && (inc || !matches!(s.as_str(), "TERMINATED" | "SUSPENDED"))
            })
            .filter_map(|t| score_trial_design(t).map(|s| (phase_tier(&t.phase), s)))
            .max_by(|(pa, sa), (pb, sb)| pa.cmp(pb).then_with(|| sa.total.cmp(&sb.total)))
            .map(|(_, s)| s)
    };
    pick_fn(false).or_else(|| pick_fn(true))
}

const SUFFIX_PIPE: &str = "|incorporated|inc|corporation|corp|limited|ltd|llc|plc|nv|bv|sa|ag|se|lp|co|company|holdings|holding|";
const GEN_SP_PIPE: &str = "|the|and|for|bio|biotech|biotechnology|biopharma|biopharmaceutical|biopharmaceuticals|bioscience|biosciences|pharma|pharmaceutical|pharmaceuticals|therapeutics|therapeutic|medicine|medicines|medical|science|sciences|health|healthcare|oncology|group|international|global|labs|laboratories|";

pub fn clean_sponsor_query(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    let mut words: Vec<_> = t
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, ',' | ';' | ':')))
        .filter(|w| !w.is_empty())
        .collect();
    while words.len() > 1 {
        let last: String = words
            .last()
            .unwrap()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if SUFFIX_PIPE.contains(&format!("|{last}|")) {
            words.pop();
        } else {
            break;
        }
    }
    if words.is_empty() {
        t.into()
    } else {
        words.join(" ")
    }
}

pub fn is_active_phase1_to_3_trial(h: &ClinicalTrialSearchHit) -> bool {
    matches!(
        h.overall_status.trim().to_ascii_uppercase().as_str(),
        "RECRUITING" | "ACTIVE_NOT_RECRUITING" | "NOT_YET_RECRUITING" | "ENROLLING_BY_INVITATION"
    ) && matches!(phase_tier(&h.phase), 1..=3)
}

pub fn sponsor_matches_query(hit_sp: &str, clean_q: &str) -> bool {
    let (sc, qc) = (clean_sponsor_query(hit_sp), clean_sponsor_query(clean_q));
    if sc.is_empty() || qc.is_empty() {
        return true;
    }
    let (sl, ql) = (sc.to_ascii_lowercase(), qc.to_ascii_lowercase());
    if sl.contains(&ql) || ql.contains(&sl) {
        return true;
    }
    let toks = |s: &str| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .map(|w| w.to_ascii_lowercase())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
    };
    let (st, qt): (HashSet<_>, _) = (toks(&sc).into_iter().collect(), toks(&qc));
    if qt.is_empty() {
        return true;
    }
    let dist: Vec<_> = qt
        .iter()
        .filter(|t| t.len() >= 3 && !GEN_SP_PIPE.contains(&format!("|{t}|")))
        .collect();
    if dist.is_empty() {
        qt.iter().all(|t| st.contains(t))
    } else {
        dist.iter().any(|t| st.contains(*t))
    }
}

pub fn select_discovered_active_trials(
    hits: Vec<ClinicalTrialSearchHit>,
    clean_q: &str,
    max_trials: usize,
) -> Vec<ClinicalTrialSearchHit> {
    let mut seen = HashSet::new();
    let mut sel: Vec<_> = hits
        .into_iter()
        .filter(|h| {
            is_active_phase1_to_3_trial(h)
                && sponsor_matches_query(&h.sponsor, clean_q)
                && seen.insert(h.nct_id.to_ascii_uppercase())
        })
        .collect();
    sel.sort_by(|a, b| {
        phase_tier(&b.phase)
            .cmp(&phase_tier(&a.phase))
            .then_with(|| {
                a.primary_completion_date
                    .unwrap_or(NaiveDate::MAX)
                    .cmp(&b.primary_completion_date.unwrap_or(NaiveDate::MAX))
            })
            .then_with(|| a.nct_id.cmp(&b.nct_id))
    });
    sel.truncate(max_trials);
    sel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::test_fixtures::{arm, outcome, proto_randomized, trial, trial_hit, ymd};
    use crate::ids::AssetId;

    fn st(ph: &str, enr: Option<i64>, proto: Option<TrialProtocolDetails>) -> ClinicalTrial {
        ClinicalTrial {
            brief_title: "Phase 3 Randomized Study".into(),
            conditions: vec!["MASH".into()],
            interventions: vec!["Drug X".into(), "Placebo".into()],
            enrollment: enr,
            primary_completion_date: Some(ymd(2027, 6, 30)),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: Some(ymd(2028, 6, 30)),
            protocol: proto,
            ..trial(AssetId::new(), "NCT05551234", ph, "RECRUITING")
        }
    }
    fn hf(e: &ClinicalTrial) -> ClinicalTrialSearchHit {
        ClinicalTrialSearchHit {
            brief_title: e.brief_title.clone(),
            sponsor: "BioCo".into(),
            conditions: e.conditions.clone(),
            interventions: e.interventions.clone(),
            enrollment: e.enrollment,
            primary_completion_date: e.primary_completion_date,
            primary_completion_precision: e.primary_completion_precision,
            completion_date: e.completion_date,
            ..trial_hit(&e.nct_id, &e.phase, &e.overall_status)
        }
    }

    #[test]
    fn phase3_double_blind_placebo_hard_endpoint_scores_a() {
        let p = TrialProtocolDetails {
            site_count: Some(45),
            countries: vec!["United States".into(), "Germany".into()],
            ..proto_randomized(
                "Overall Survival (OS)",
                vec![
                    arm("Drug X", "EXPERIMENTAL"),
                    arm("Placebo", "PLACEBO_COMPARATOR"),
                ],
            )
        };
        let s = score_trial_design(&st("Phase 3", Some(420), Some(p))).unwrap();
        assert!(
            s.total == dec!(100)
                && s.grade == "A"
                && s.endpoint_hardness == HardClinical
                && s.flags.is_empty()
        );
    }

    #[test]
    fn phase2_open_label_single_arm_biomarker_scores_low_with_flags() {
        let p = TrialProtocolDetails {
            allocation: Some("NA".into()),
            intervention_model: Some("SINGLE_GROUP".into()),
            masking: Some("NONE".into()),
            site_count: Some(1),
            countries: vec!["United States".into()],
            arm_groups: vec![arm("Drug Y", "EXPERIMENTAL")],
            primary_outcomes: vec![outcome(
                "Exploratory serum cytokine biomarker change",
                "12 weeks",
            )],
            ..Default::default()
        };
        let s = score_trial_design(&st("Phase 2", Some(18), Some(p))).unwrap();
        assert!(s.total == dec!(19) && s.grade == "F");
        for kw in ["Single-arm", "Open-label", "Single-center"] {
            assert!(s.flags.iter().any(|f| f.contains(kw)));
        }
    }

    #[test]
    fn endpoint_hardness_override_changes_score() {
        let p = TrialProtocolDetails {
            intervention_model: None,
            site_count: Some(10),
            ..proto_randomized(
                "Custom composite index",
                vec![
                    arm("Active", "EXPERIMENTAL"),
                    arm("Placebo", "PLACEBO_COMPARATOR"),
                ],
            )
        };
        let mut tr = st("Phase 2", Some(130), Some(p));
        let b = score_trial_design(&tr).unwrap();
        assert!(b.endpoint_hardness == Unknown && !b.endpoint_hardness_is_override);
        tr.endpoint_hardness_override = Some(HardClinical);
        let o = score_trial_design(&tr).unwrap();
        assert!(
            o.endpoint_hardness == HardClinical
                && o.endpoint_hardness_is_override
                && o.total == b.total + dec!(15)
        );
    }

    #[test]
    fn first_protocol_backfill_does_not_emit_false_amendments() {
        let ex = st("Phase 2", Some(100), None);
        let fr = ClinicalTrialSearchHit {
            protocol: Some(TrialProtocolDetails {
                primary_outcomes: vec![outcome("PFS", "")],
                has_results: true,
                ..Default::default()
            }),
            ..hf(&ex)
        };
        let d = diff_trial_protocol(&ex, &fr);
        assert!(!d.has_changes() && d.amendments.is_empty());
    }

    #[test]
    fn protocol_amendment_detects_enrollment_cut_endpoint_swap_and_results() {
        let op = TrialProtocolDetails {
            primary_outcomes: vec![outcome("Overall Survival", "")],
            arm_groups: vec![
                arm("High Dose", "EXPERIMENTAL"),
                arm("Low Dose", "EXPERIMENTAL"),
                arm("Placebo", "PLACEBO_COMPARATOR"),
            ],
            ..Default::default()
        };
        let ex = st("Phase 3", Some(400), Some(op));
        let np = TrialProtocolDetails {
            primary_outcomes: vec![outcome("Progression-Free Survival", "")],
            arm_groups: vec![
                arm("High Dose", "EXPERIMENTAL"),
                arm("Placebo", "PLACEBO_COMPARATOR"),
            ],
            has_results: true,
            ..Default::default()
        };
        let (_, d, rev) = apply_trial_hit(
            &ex,
            &ClinicalTrialSearchHit {
                enrollment: Some(280),
                protocol: Some(np),
                ..hf(&ex)
            },
            Utc::now(),
        );
        assert!(d.has_changes() && rev.unwrap().amendments.len() == 4);
        assert!(
            d.amendments
                .iter()
                .any(|a| a.kind == EnrollmentChanged && a.severity == ACrit)
                && d.amendments
                    .iter()
                    .any(|a| a.kind == PrimaryEndpointChanged && a.severity == ACrit)
        );
        assert!(
            d.amendments.iter().any(|a| a.kind == ArmsChanged)
                && d.amendments.iter().any(|a| a.kind == ResultsPosted)
        );
    }

    #[test]
    fn landscape_summary_categorizes_rivals_and_graveyard_stop_reasons() {
        let mk = |nct, tl: &str, sp: &str, ph, stt, enr, pcd, proto| ClinicalTrialSearchHit {
            brief_title: tl.into(),
            sponsor: sp.into(),
            conditions: vec!["MASH".into()],
            enrollment: Some(enr),
            primary_completion_date: pcd,
            primary_completion_precision: pcd.map(|_| DatePrecision::Month),
            protocol: Some(proto),
            ..trial_hit(nct, ph, stt)
        };
        let p = |sc: Option<&str>, ws: Option<&str>, hr| TrialProtocolDetails {
            sponsor_class: sc.map(str::to_string),
            why_stopped: ws.map(str::to_string),
            has_results: hr,
            ..Default::default()
        };
        let hits = vec![
            mk(
                "NCT00000001",
                "Active Rival",
                "BigPharma",
                "Phase 3",
                "RECRUITING",
                500,
                Some(ymd(2027, 3, 31)),
                p(Some("INDUSTRY"), None, false),
            ),
            mk(
                "NCT00000002",
                "Failed Rival",
                "OldBio",
                "Phase 2",
                "TERMINATED",
                150,
                Some(ymd(2024, 6, 30)),
                p(
                    Some("INDUSTRY"),
                    Some("Terminated for futility at interim analysis"),
                    true,
                ),
            ),
            mk(
                "NCT00000003",
                "Toxic Rival",
                "ToxBio",
                "Phase 2",
                "SUSPENDED",
                80,
                None,
                p(None, Some("FDA clinical hold due to hepatotoxicity"), false),
            ),
        ];
        let r = summarize_landscape(
            LandscapeQuery {
                condition: "MASH".into(),
                ..Default::default()
            },
            hits,
        );
        assert!(
            r.summary.total_hits == 3
                && r.summary.active_count == 1
                && r.summary.graveyard_count == 2
                && r.summary.industry_count == 2
                && r.summary.with_results_count == 1
        );
        assert_eq!(r.summary.earliest_active_completion, Some(ymd(2027, 3, 31)));
        assert!(
            r.summary
                .stop_reasons
                .iter()
                .any(|s| s.category == EfficacyFutility && s.count == 1)
                && r.summary
                    .stop_reasons
                    .iter()
                    .any(|s| s.category == SafetyToxicity && s.count == 1)
        );
    }

    #[test]
    fn endpoint_hardness_uses_word_boundaries_and_avoids_substring_false_positives() {
        let qtc = vec![outcome(
            "Change from baseline in QTcF corrected interval",
            "",
        )];
        assert!(
            classify_endpoint_hardness(&qtc, "Phase 1") == SafetyPk
                && classify_endpoint_hardness(&qtc, "Phase 2") == Unknown
        );
        for (ep, ph, exp) in [
            (
                "Pharmaceutical acceptability questionnaire",
                "Phase 2",
                Unknown,
            ),
            (
                "Viral RNA positivity by RT-PCR assay",
                "Phase 2",
                ExploratoryBiomarker,
            ),
            ("Rate of pCR at surgery", "Phase 3", ValidatedSurrogate),
            (
                "Change in amyloid plaque burden via (PET) scan",
                "Phase 2",
                ExploratoryBiomarker,
            ),
            ("Incidence of TEAEs and DLTs", "Phase 1", SafetyPk),
        ] {
            assert_eq!(classify_endpoint_hardness(&[outcome(ep, "")], ph), exp);
        }
    }

    #[test]
    fn stop_reason_handles_negated_safety_and_word_boundaries() {
        for (txt, exp) in [
            (
                "Terminated for futility; no safety concerns",
                EfficacyFutility,
            ),
            (
                "Business decision; not related to safety or efficacy",
                BusinessStrategic,
            ),
            (
                "Strategic portfolio decision regarding composite endpoint",
                BusinessStrategic,
            ),
            ("Slow enrollment at clinical sites", EnrollmentOperational),
        ] {
            assert_eq!(classify_stop_reason(Some(txt)), exp);
        }
    }

    #[test]
    fn apply_trial_hit_without_protocol_does_not_synthesize_stub_protocol() {
        let ex = st("Phase 2", Some(100), None);
        let (nx, d, rv) = apply_trial_hit(&ex, &hf(&ex), Utc::now());
        assert!(
            nx.protocol.is_none()
                && score_trial_design(&nx).is_none()
                && !d.has_changes()
                && rv.is_none()
        );
    }

    #[test]
    fn results_posted_is_not_a_red_flag_and_lead_rigor_prefers_active_trials() {
        let arms = || {
            vec![
                arm("Drug", "EXPERIMENTAL"),
                arm("Placebo", "PLACEBO_COMPARATOR"),
            ]
        };
        let strong = TrialProtocolDetails {
            site_count: Some(25),
            countries: vec!["United States".into()],
            has_results: true,
            ..proto_randomized("Overall Survival", arms())
        };
        let mut term = st("Phase 3", Some(400), Some(strong.clone()));
        term.overall_status = "TERMINATED".into();
        let sc = score_trial_design(&st("Phase 3", Some(400), Some(strong))).unwrap();
        assert!(
            !sc.flags.iter().any(|f| f.contains("Results posted"))
                && sc
                    .dimensions
                    .iter()
                    .any(|d| d.key == "site_breadth" && d.detail == "25 sites in 1 country")
        );
        let act = st(
            "Phase 2",
            Some(120),
            Some(TrialProtocolDetails {
                intervention_model: None,
                site_count: Some(10),
                ..proto_randomized("Progression-Free Survival", arms())
            }),
        );
        assert!(
            compute_lead_trial_rigor(&[term.clone(), act.clone()])
                .unwrap()
                .total
                == score_trial_design(&act).unwrap().total
                && compute_lead_trial_rigor(&[term]).unwrap().grade == "A"
        );
    }

    #[test]
    fn diff_trial_protocol_detects_phase_8b_amendment_kinds() {
        let op = TrialProtocolDetails {
            site_count: Some(40),
            countries: vec![
                "United States".into(),
                "Germany".into(),
                "France".into(),
                "Spain".into(),
            ],
            primary_outcomes: vec![outcome("Progression-Free Survival", "12 months")],
            secondary_outcomes: vec![outcome("Overall Survival", "24 months")],
            eligibility_criteria: Some(
                "Inclusion Criteria:\n- ECOG 0-1\n- PD-L1 >= 50%\n- 1 prior line".into(),
            ),
            ..Default::default()
        };
        let ex = st("Phase 3", Some(300), Some(op));
        let np = TrialProtocolDetails {
            site_count: Some(22), countries: vec!["United States".into(), "Germany".into()],
            primary_outcomes: vec![outcome("Progression-Free Survival", "18 months")], secondary_outcomes: vec![outcome("Objective Response Rate", "12 months")],
            eligibility_criteria: Some("Inclusion Criteria:\n- ECOG 0-2\n- All-comers\n- 1 to 3 prior lines of systemic therapy".into()), ..Default::default()
        };
        let d = diff_trial_protocol(
            &ex,
            &ClinicalTrialSearchHit {
                protocol: Some(np),
                ..hf(&ex)
            },
        );
        for k in [
            OutcomeTimeframeChanged,
            SecondaryOutcomeChanged,
            EligibilityChanged,
            SiteFootprintShrunk,
        ] {
            assert!(d.amendments.iter().any(|a| a.kind == k));
        }
    }

    #[test]
    fn clean_sponsor_query_strips_corporate_legal_suffixes() {
        for (raw, exp) in [
            ("VIKING THERAPEUTICS, INC.", "VIKING THERAPEUTICS"),
            ("Alumis Inc.", "Alumis"),
            ("Abivax S.A.", "Abivax"),
            (
                "Structure Therapeutics Holdings Ltd.",
                "Structure Therapeutics",
            ),
            ("Inc.", "Inc."),
        ] {
            assert_eq!(clean_sponsor_query(raw), exp);
        }
    }

    #[test]
    fn select_discovered_active_trials_filters_phase_status_and_sponsor() {
        let mk = |nct, sp: &str, ph, stt, pcd| ClinicalTrialSearchHit {
            sponsor: sp.into(),
            primary_completion_date: pcd,
            ..trial_hit(nct, ph, stt)
        };
        let hits = vec![
            mk(
                "NCT01000001",
                "Viking Therapeutics, Inc.",
                "PHASE1",
                "RECRUITING",
                Some(ymd(2027, 9, 1)),
            ),
            mk(
                "NCT01000002",
                "Viking Therapeutics, Inc.",
                "PHASE3",
                "ACTIVE_NOT_RECRUITING",
                Some(ymd(2027, 6, 1)),
            ),
            mk(
                "NCT01000002",
                "Viking Therapeutics, Inc.",
                "PHASE3",
                "ACTIVE_NOT_RECRUITING",
                Some(ymd(2027, 6, 1)),
            ),
            mk(
                "NCT01000003",
                "Viking Therapeutics, Inc.",
                "PHASE2",
                "COMPLETED",
                Some(ymd(2026, 1, 1)),
            ),
            mk(
                "NCT01000004",
                "Viking Therapeutics, Inc.",
                "PHASE4",
                "RECRUITING",
                Some(ymd(2027, 3, 1)),
            ),
            mk(
                "NCT01000005",
                "Big Pharma Corp.",
                "PHASE3",
                "RECRUITING",
                Some(ymd(2027, 2, 1)),
            ),
        ];
        let ids: Vec<_> = select_discovered_active_trials(hits, "VIKING THERAPEUTICS", 10)
            .into_iter()
            .map(|h| h.nct_id)
            .collect();
        assert_eq!(ids, vec!["NCT01000002", "NCT01000001"]);
    }
}
