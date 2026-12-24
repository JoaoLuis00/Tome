//! Pure Markdown renderer for full single-asset research dossiers.

use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::Datelike;
use rust_decimal::{Decimal, dec};

use crate::domain::alerts::AssetDossier;
use crate::domain::funds::PutCall::*;
use crate::domain::research::RunwayStatus::*;
use crate::engine::math::pick;

macro_rules! wl {
    ($o:expr) => {{ let _ = writeln!($o); }};
    ($o:expr, $($a:tt)*) => {{ let _ = writeln!($o, $($a)*); }};
}

fn ws_clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn md_cell(raw: &str) -> String {
    let c = raw.replace("\r\n", " ").replace(['\n', '\r'], " ");
    let t = c.trim();
    pick(t.is_empty(), "—".into(), t.replace('|', "\\|"))
}

fn fmt_amt(v: Decimal, ccy: &str) -> String {
    let (a, sg) = (v.abs(), pick(v.is_sign_negative(), "-", ""));
    let is_u = ccy.eq_ignore_ascii_case("USD");
    let (pre, suf) = (
        pick(is_u, "$", ""),
        pick(is_u, String::new(), format!(" {ccy}")),
    );
    if a >= dec!(1_000_000_000) {
        let x = a / dec!(1_000_000_000);
        format!("{sg}{pre}{x:.2}B{suf}")
    } else if a >= dec!(1_000_000) {
        let x = a / dec!(1_000_000);
        format!("{sg}{pre}{x:.1}M{suf}")
    } else if a >= dec!(1_000) {
        let x = a / dec!(1_000);
        format!("{sg}{pre}{x:.1}K{suf}")
    } else {
        format!("{sg}{pre}{a:.2}{suf}")
    }
}

fn fmt_usd(v: Decimal) -> String {
    fmt_amt(v, "USD")
}

pub fn render_dossier_markdown(d: &AssetDossier) -> String {
    let mut o = String::new();
    let a = &d.asset;
    let (tk, nm, ex) = (a.ticker(), a.name(), a.exchange());
    let (at, cy, ys) = (
        a.asset_type(),
        a.currency(),
        a.yahoo_symbol().unwrap_or(tk.as_str()),
    );
    wl!(o, "# {tk} — {nm} ({ex})\n");
    wl!(
        o,
        "- **Asset Type:** {at:?} | **Currency:** {cy} | **Yahoo Symbol:** `{ys}`"
    );
    if let Some(ref cik) = d.sec_cik {
        wl!(o, "- **SEC CIK:** `{cik}`");
    }
    if let Some(ref ir) = d.ir_rss_url {
        wl!(o, "- **Company IR RSS:** {ir}");
    }
    wl!(
        o,
        "- **Exported:** {}\n",
        d.generated_at.format("%Y-%m-%d %H:%M UTC")
    );

    if let Some(ref m) = d.market {
        wl!(o, "## Market Snapshot & Wall Street Consensus");
        let mc = m.currency.unwrap_or(cy);
        if let Some(p) = m.price {
            let chg = m.day_change_pct.map_or_else(String::new, |c| {
                let sg = pick(c.is_sign_negative(), "", "+");
                format!(" ({sg}{c:.2}%)")
            });
            wl!(o, "- **Last Price:** {} {mc}{chg}", p.round_dp(2));
        }
        if let Some(mc_v) = m.market_cap {
            wl!(o, "- **Market Cap:** {}", fmt_amt(mc_v, &mc.to_string()));
        }
        if m.recommendation_key.is_some() || m.target_mean.is_some() {
            let cnt = m
                .analyst_count
                .map_or_else(String::new, |n| format!(" ({n} analysts)"));
            let rk = m.recommendation_key.as_deref().unwrap_or("—");
            wl!(o, "- **Consensus Rating:** {rk}{cnt}");
            if let Some(mn) = m.target_mean {
                let rng = m
                    .target_low
                    .zip(m.target_high)
                    .map_or_else(String::new, |(l, h)| {
                        format!(" (Range: {} – {})", l.round_dp(2), h.round_dp(2))
                    });
                wl!(o, "- **Consensus Price Target:** {}{rng}", mn.round_dp(2));
            }
        }
        wl!(o);
    }

    wl!(o, "## Living Thesis");
    if let Some(ref th) = d.thesis {
        let fv = th
            .fair_value
            .map_or_else(|| "—".into(), |v| format!("{} {cy}", v.round_dp(2)));
        let (st, cv, bd) = (th.stance, th.conviction, th.body_md.trim());
        wl!(
            o,
            "- **Stance:** `{st}` | **Conviction:** `{cv}` | **Personal Fair Value:** {fv}"
        );
        wl!(
            o,
            "- **Last Updated:** {}\n",
            th.updated_at.format("%Y-%m-%d")
        );
        if !bd.is_empty() {
            wl!(o, "{bd}\n");
        }
    } else {
        wl!(o, "_No living thesis recorded yet._\n");
    }

    if !d.analyst_ratings.is_empty() {
        wl!(
            o,
            "## Investment Bank Ratings & Price Targets\n| Date | Firm | Rating | Action | Target | Prior |\n| :--- | :--- | :--- | :--- | ---: | ---: |"
        );
        let fp = |v: Option<Decimal>| v.map_or_else(|| "—".into(), |x| x.round_dp(2).to_string());
        for r in &d.analyst_ratings {
            let (dt, fm, rt, ac) = (
                r.rating_date,
                md_cell(&r.firm),
                md_cell(&r.rating),
                r.action,
            );
            wl!(
                o,
                "| {dt} | {fm} | {rt} | {ac} | {} | {} |",
                fp(r.price_target),
                fp(r.prior_price_target)
            );
        }
        wl!(o);
    }

    if let Some(ref rw) = d.runway {
        let rc = &rw.reporting_currency;
        let fc = |v: Option<Decimal>| v.map_or_else(|| "—".into(), |c| fmt_amt(c, rc));
        let burn = rw.monthly_burn.map_or_else(
            || "—".into(),
            |m| format!("{}/mo ({}/Q)", fmt_amt(m, rc), fmt_amt(m * dec!(3), rc)),
        );
        let months = match rw.status {
            CashFlowPositive => "Cash-flow positive".into(),
            Burning => match (
                rw.runway_months,
                rw.reported_runway_months,
                rw.anchor_date,
                rw.elapsed_months,
            ) {
                (Some(rm), Some(rp), Some(ad), Some(_)) if rm != rp => {
                    format!("{rm:.1} months est. ({rp:.1}m as of {ad})")
                }
                (Some(rm), _, _, _) => format!("{rm:.1} months"),
                _ => "—".into(),
            },
            Unknown => "Unknown".into(),
        };
        wl!(
            o,
            "## Cash Runway & Dilution\n- **Total Cash:** {}",
            fc(rw.total_cash)
        );
        if let Some(dt) = rw.total_debt {
            let ov = pick(rw.debt_is_override, " (override)", "");
            wl!(o, "- **Total Debt:** {}{ov}", fmt_amt(dt, rc));
            if let Some(net) = rw.net_cash {
                wl!(o, "- **Net Cash:** {}", fmt_amt(net, rc));
            }
        }
        wl!(
            o,
            "- **Operating Burn:** {burn}\n- **Runway:** {months} (`{:?}`)",
            rw.tier
        );
        if let Some(dt) = rw.cash_out_date {
            wl!(o, "- **Projected Cash-Out Date:** {dt}");
        }
        if let Some(d1) = rw.dilution_1y_pct {
            wl!(o, "- **1Y Share Dilution:** {d1:.1}%");
        }
        if let Some(d3) = rw.dilution_3y_pct {
            wl!(o, "- **3Y Share Dilution:** {d3:.1}%");
        }
        if let Some(ref fin) = d.biotech_financials {
            if let Some(ref n) = fin.stated_runway_note {
                wl!(o, "- **Management Stated Runway:** {n}");
            }
            if let Some(ref s) = fin.shelf_atm_notes {
                wl!(o, "- **Shelf / ATM Notes:** {s}");
            }
        }
        wl!(o);
    }

    if !d.programs.is_empty() {
        let vmap: HashMap<_, _> = d
            .pipeline_valuation
            .as_ref()
            .map(|pv| pv.programs.iter().map(|v| (v.program_id, v)).collect())
            .unwrap_or_default();
        wl!(
            o,
            "## Drug Pipeline & rNPV-lite\n| Program | Stage | Modality | Indication | Partner | Peak Sales ($) | Manual PoS | Evidence PoS |\n| :--- | :--- | :--- | :--- | :--- | ---: | ---: | ---: |"
        );
        for p in &d.programs {
            let ep = vmap
                .get(&p.id)
                .and_then(|v| v.evidence_pos_pct)
                .map_or_else(|| "—".into(), |v| format!("{}%", v.round_dp(1)));
            let (nm, ld, st, mo) = (
                md_cell(&p.name),
                pick(p.is_lead, " (Lead)", ""),
                p.stage,
                p.modality,
            );
            let (ind, pt) = (
                md_cell(&p.indication),
                md_cell(p.partner_name.as_deref().unwrap_or("")),
            );
            let (pk, ps) = (
                p.peak_sales_usd.map_or_else(|| "—".into(), fmt_usd),
                p.probability_of_success
                    .map_or_else(|| "—".into(), |v| format!("{}%", v.round_dp(0))),
            );
            wl!(
                o,
                "| {nm}{ld} | {st} | {mo} | {ind} | {pt} | {pk} | {ps} | {ep} |"
            );
        }
        if let Some(ref pv) = d.pipeline_valuation {
            wl!(o);
            if let Some(pk) = pv.total_risk_adjusted_peak_sales_usd {
                wl!(
                    o,
                    "- **Total Risk-Adjusted Peak Sales (Manual PoS):** {}",
                    fmt_usd(pk)
                );
            }
            if let Some(v) = pv.total_pipeline_value_usd {
                wl!(
                    o,
                    "- **Estimated Pipeline Value (Manual rNPV-lite):** {}",
                    fmt_usd(v)
                );
            }
            if let Some(r) = pv.pipeline_to_ev_ratio {
                wl!(o, "- **Pipeline Value / EV (Manual):** {r:.2}x");
            }
            if let Some(pk) = pv.evidence_total_risk_adjusted_peak_sales_usd {
                wl!(
                    o,
                    "- **Total Risk-Adjusted Peak Sales (Evidence PoS):** {}",
                    fmt_usd(pk)
                );
            }
            if let Some(v) = pv.evidence_total_pipeline_value_usd {
                let rs = pv
                    .evidence_pipeline_to_ev_ratio
                    .map_or_else(String::new, |r| format!(" ({r:.2}x EV)"));
                wl!(
                    o,
                    "- **Evidence-Anchored Pipeline Value:** {}{rs}",
                    fmt_usd(v)
                );
            }
        }
        wl!(o);
    }

    if !d.readouts.is_empty() {
        wl!(
            o,
            "## Clinical Readouts & Statistical Audit\n| NCT | Readout | Endpoint | p-value | Verdict | Audit Grade | Flags |\n| :--- | :--- | :--- | ---: | :--- | :---: | :--- |"
        );
        for item in &d.readouts {
            let (r, au) = (&item.readout, &item.audit);
            let ps = r.p_value.map_or_else(
                || "—".into(),
                |p| {
                    pick(
                        r.p_value_is_nominal,
                        format!("{p} (nominal)"),
                        p.to_string(),
                    )
                },
            );
            let fl = pick(
                au.flags.is_empty(),
                "None".into(),
                au.flags
                    .iter()
                    .map(|f| f.title.as_str())
                    .collect::<Vec<_>>()
                    .join("; "),
            );
            let (nc, ti, ep, pms) = (
                md_cell(&item.nct_id),
                md_cell(&r.title),
                md_cell(&r.primary_endpoint_name),
                md_cell(&ps),
            );
            let (vd, gr, cs, flc) = (
                md_cell(&au.statistical_verdict),
                &au.grade,
                au.credibility_score.round_dp(0),
                md_cell(&fl),
            );
            wl!(
                o,
                "| {nc} | {ti} | {ep} | {pms} | {vd} | {gr} ({cs}/100) | {flc} |"
            );
        }
        wl!(o);
    }

    if !d.translational_assessments.is_empty() {
        wl!(o, "## Translational Fidelity Matrix");
        for tr in &d.translational_assessments {
            let sm = &tr.summary;
            let sc = sm.total_score.map_or_else(
                || "Unscored".into(),
                |s| format!("{s}/100 (Grade {})", sm.grade.as_deref().unwrap_or("—")),
            );
            wl!(
                o,
                "### {} — {sc} ({}/5 pillars)",
                ws_clean(&tr.program_name),
                sm.assessed_pillars
            );
            for p in &sm.pillars {
                let s = p
                    .score
                    .map_or_else(|| "—".into(), |v| format!("{v}/{}", p.max_score));
                let cn = ws_clean(&p.notes);
                let (au, nt, lb) = (
                    pick(p.is_auto_suggested, " *(auto)*", ""),
                    pick(cn.is_empty(), String::new(), format!(" — {cn}")),
                    &p.label,
                );
                wl!(o, "- **{lb}:** {s}{au}{nt}");
            }
            if !sm.flags.is_empty() {
                wl!(o, "- **Flags:** {}", sm.flags.join("; "));
            }
            wl!(o);
        }
    }

    if !d.fda_labels.is_empty() {
        wl!(
            o,
            "## FDA Class Safety & Standard of Care Labels\n| Drug | Application | Role | Boxed Warning | Pharm Class |\n| :--- | :--- | :--- | :--- | :--- |"
        );
        for l in &d.fda_labels {
            let (b, g) = (l.brand_name.trim(), l.generic_name.trim());
            let disp = if g.is_empty() || g.eq_ignore_ascii_case(b) {
                b.into()
            } else if b.is_empty() {
                g.into()
            } else {
                format!("{b} ({g})")
            };
            let (dc, ap) = (
                md_cell(&disp),
                md_cell(l.application_number.as_deref().unwrap_or("")),
            );
            let (rl, bw, pc) = (
                pick(l.is_soc_benchmark, "SoC Benchmark", "Class Comparator"),
                pick(l.has_boxed_warning, "YES — Boxed Warning", "None"),
                md_cell(&l.pharm_class.join(", ")),
            );
            wl!(o, "| {dc} | {ap} | {rl} | {bw} | {pc} |");
        }
        wl!(o);
    }

    if !d.operational_convergence.is_empty() {
        wl!(o, "## Operational Distress Convergence");
        for cl in &d.operational_convergence {
            let (sv, ti, ws, we, sm) = (
                cl.severity.as_str().to_uppercase(),
                &cl.title,
                cl.window_start,
                cl.window_end,
                &cl.summary,
            );
            wl!(o, "- **[{sv}]** {ti} ({ws} to {we}): {sm}");
            for s in &cl.signals {
                wl!(o, "  - `{}` ({}): {}", s.source, s.date, s.summary);
            }
        }
        wl!(o);
    }

    if !d.catalyst_rubrics.is_empty() {
        wl!(
            o,
            "## Pre-Catalyst Kill-Switch TPP Rubrics\n| Catalyst | Verdict | Hurdles | Locked PoS (Man / Ev) | Goalpost Drift |\n| :--- | :--- | :--- | :--- | :--- |"
        );
        for item in &d.catalyst_rubrics {
            let (r, ev) = (&item.rubric, &item.evaluation);
            let mut h = Vec::new();
            if let Some(v) = r.min_delta_pp {
                h.push(format!("Δ>={v}"));
            }
            if let Some(v) = r.max_hr {
                h.push(format!("HR<={v}"));
            }
            if let Some(v) = r.max_p_value {
                h.push(format!("p<={v}"));
            }
            if r.require_itt {
                h.push("ITT".into());
            }
            if let Some(v) = r.max_sae_rate_pct {
                h.push(format!("SAE<={v}%"));
            }
            if let Some(v) = r.max_ae_discontinuation_pct {
                h.push(format!("AE-disc<={v}%"));
            }
            let fp = |v: Option<Decimal>| v.map_or_else(|| "—".into(), |x| format!("{x}%"));
            let drift = pick(
                ev.goalpost_drift_detected,
                format!("DRIFT ({})", ev.drift_reasons.len()),
                "Clean".into(),
            );
            let (ct, vr, hc) = (
                md_cell(&item.catalyst_title),
                ev.verdict.label(),
                md_cell(&h.join(", ")),
            );
            wl!(
                o,
                "| {ct} | {vr} | {hc} | {} / {} | {drift} |",
                fp(r.locked_manual_pos_pct),
                fp(r.locked_evidence_pos_pct)
            );
        }
        wl!(o);
    }

    if !d.targets.is_empty() {
        wl!(
            o,
            "## Biological Targets & Validation\n| Target | Ensembl / UniProt | Pathway | Linked Programs | Genetic Validation | Safety Liabilities |\n| :--- | :--- | :--- | :--- | :--- | ---: |"
        );
        for t in &d.targets {
            let ids: Vec<_> = [t.ensembl_id.as_deref(), t.uniprot_id.as_deref()]
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let gv = t.biology_summary.as_ref().map_or_else(
                || "Unsynced".into(),
                |s| {
                    s.genetic_validation_score.map_or_else(
                        || s.genetic_validation_tier.to_string(),
                        |sc| {
                            format!(
                                "{} ({})",
                                s.genetic_validation_tier,
                                crate::engine::target_biology::format_genetic_score(sc)
                            )
                        },
                    )
                },
            );
            let sf = t
                .biology_summary
                .as_ref()
                .map_or_else(|| "—".into(), |s| s.safety_liability_count.to_string());
            let (hg, nm) = (md_cell(&t.hgnc_symbol), md_cell(&t.name));
            let (idc, pw, lp, gvc) = (
                md_cell(&pick(ids.is_empty(), "—".into(), ids.join(" / "))),
                md_cell(t.pathway.as_deref().unwrap_or("—")),
                md_cell(&t.linked_programs.join(", ")),
                md_cell(&gv),
            );
            wl!(
                o,
                "| **{hg}** ({nm}) | {idc} | {pw} | {lp} | {gvc} | {sf} |"
            );
        }
        wl!(o);
    }

    if !d.literature.is_empty() {
        wl!(
            o,
            "## Literature & Preclinical Evidence\n| Year | Source | Title | Citations | Preclinical Rigor |\n| ---: | :--- | :--- | ---: | :--- |"
        );
        for p in &d.literature {
            let yr = p
                .pub_year
                .or_else(|| p.published_date.map(|dt| dt.year()))
                .map_or_else(|| "—".into(), |y| y.to_string());
            let rig = p
                .preclinical_rigor
                .as_ref()
                .and_then(|c| {
                    crate::engine::target_biology::score_preclinical_rigor(
                        c,
                        p.effective_is_preprint(),
                    )
                })
                .map_or_else(
                    || "—".into(),
                    |r| {
                        format!(
                            "{} ({:.1}/100, {}/{})",
                            r.grade, r.score, r.evaluated_count, r.total_criteria
                        )
                    },
                );
            wl!(
                o,
                "| {yr} | {} | {} | {} | {} |",
                p.source.label(),
                md_cell(&p.title),
                p.cited_by_count,
                md_cell(&rig)
            );
        }
        wl!(o);
    }

    if !d.trials.is_empty() {
        wl!(
            o,
            "## Tracked Clinical Trials\n| NCT ID | Phase | Status | Rigor | Primary Completion | Primary Endpoint / Title |\n| :--- | :--- | :--- | :--- | :--- | :--- |"
        );
        for t in &d.trials {
            let pc = t
                .primary_completion_date
                .map_or_else(|| "—".into(), |dt| dt.to_string());
            let rig = crate::engine::trial_analysis::score_trial_design(t).map_or_else(
                || "—".into(),
                |r| format!("{} ({}/100)", r.grade, r.total.round_dp(0)),
            );
            let mut desc = t.brief_title.clone();
            if let Some(pr) = &t.protocol {
                if let Some(ep) = pr.primary_outcomes.first() {
                    desc.push_str(&format!(" — Primary: {}", ep.measure));
                }
                if let Some(why) = &pr.why_stopped {
                    desc.push_str(&format!(" [STOPPED: {why}]"));
                }
                if pr.has_results {
                    desc.push_str(" [Results Posted]");
                }
            }
            let (nc, ph, st, rg, ds) = (
                md_cell(&t.nct_id),
                md_cell(&t.phase),
                md_cell(&t.overall_status),
                md_cell(&rig),
                md_cell(&desc),
            );
            wl!(o, "| {nc} | {ph} | {st} | {rg} | {pc} | {ds} |");
        }
        wl!(o);
    }

    if !d.catalysts.is_empty() {
        wl!(
            o,
            "## Catalysts\n| Date | Title | Type | Impact | Outcome |\n| :--- | :--- | :--- | :--- | :--- |"
        );
        for c in &d.catalysts {
            let (dl, ti, ct, im, oc) = (
                md_cell(&c.date_label),
                md_cell(&c.title),
                c.catalyst_type,
                c.impact,
                c.outcome,
            );
            wl!(o, "| {dl} | {ti} | {ct} | {im} | {oc} |");
        }
        wl!(o);
    }

    if let Some(ref fo) = d.fund_ownership
        && !fo.rows.is_empty()
    {
        wl!(
            o,
            "## Tracked Specialist Hedge Fund Ownership\n- **Consensus:** {} tracked fund(s) holding ({} new/added last quarter)\n",
            fo.holders_count,
            fo.added_or_new_count
        );
        wl!(
            o,
            "| Fund | Type | Period | Shares | Value ($) | % of Fund | Action |\n| :--- | :--- | :--- | ---: | ---: | ---: | :--- |"
        );
        for h in &fo.rows {
            let lbl = pick(
                h.fund_short_name.trim().is_empty(),
                &h.fund_name,
                &h.fund_short_name,
            );
            let leg = match h.put_call {
                Equity => "Equity",
                Call => "CALL",
                Put => "PUT",
            };
            let (fc, pr, sh, vu, pw, ac) = (
                md_cell(lbl),
                h.period_of_report,
                h.shares,
                fmt_usd(h.value_usd),
                h.portfolio_weight_pct,
                h.action,
            );
            wl!(o, "| {fc} | {leg} | {pr} | {sh} | {vu} | {pw:.2}% | {ac} |");
        }
        wl!(o);
    }

    if !d.filings.is_empty() {
        wl!(o, "## Recent SEC Filings");
        for f in d.filings.iter().take(15) {
            let (fd, ft, ct, ds, su) = (
                f.filing_date,
                &f.form_type,
                &f.category,
                f.description.as_deref().unwrap_or(""),
                &f.sec_url,
            );
            wl!(o, "- **{fd}** `{ft}` ({ct}) — {ds} [SEC]({su})");
        }
        wl!(o);
    }

    if !d.press_releases.is_empty() {
        wl!(o, "## Recent Press Releases");
        for pr in d.press_releases.iter().take(15) {
            let lnk = pr
                .url
                .as_deref()
                .map_or_else(String::new, |u| format!(" ([link]({u}))"));
            let (dt, sr, mt, ti) = (
                pr.published_at.format("%Y-%m-%d"),
                &pr.source,
                pick(pr.is_material_pr, " **[MATERIAL]**", ""),
                &pr.title,
            );
            wl!(o, "- **{dt}** ({sr}){mt} — {ti}{lnk}");
        }
        wl!(o);
    }

    if !d.notes.is_empty() {
        wl!(o, "## Research Journal");
        for n in &d.notes {
            wl!(o, "### {} — {} (`{}`)", n.note_date, n.title, n.category);
            if !n.body_md.trim().is_empty() {
                wl!(o, "\n{}", n.body_md.trim());
            }
            wl!(o);
        }
    }

    o
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::alerts::{DossierMarketSnapshot, PressRelease};
    use crate::domain::asset::Currency;
    use crate::domain::clinical_evidence::{
        DossierReadoutSummary, DossierTranslationalSummary, FdaDrugLabel,
        ReadoutAnalysisPopulation, ReadoutAuditReport, ReadoutEndpointType, ReadoutSource,
        TranslationalPillarDetail, TranslationalPillarKey, TranslationalScoreSummary, TrialReadout,
    };
    use crate::domain::funds::{
        FundCategory, FundPositionAction, TickerFundOwnershipRow, TickerFundOwnershipSummary,
    };
    use crate::domain::research::{
        AssetThesis, Catalyst, CatalystImpact, Conviction, RunwaySummary, RunwayTier, ThesisStance,
    };
    use crate::domain::target_biology::{
        DossierTargetSummary, GeneticValidationTier, LiteraturePaper, PreclinicalRigorChecklist,
        PublicationSource, TargetBiologySummary,
    };
    use crate::engine::test_fixtures::{asset, asset_ccy, base_dossier, catalyst, fda_label, ymd};
    use crate::ids::{
        BiologicalTargetId, ClinicalTrialId, DrugProgramId, LiteraturePaperId, TrackedFundId,
        TrialReadoutId,
    };

    #[test]
    fn renders_complete_markdown_dossier() {
        let (a, now) = (asset("VKTX"), Utc::now());
        let d = AssetDossier {
            sec_cik: Some("0001607678".into()),
            ir_rss_url: Some("https://ir.vikingtherapeutics.com/rss".into()),
            market: Some(DossierMarketSnapshot {
                price: Some(dec!(42.50)),
                currency: Some(Currency::Usd),
                day_change_pct: Some(dec!(3.25)),
                market_cap: Some(dec!(4_700_000_000)),
                target_low: Some(dec!(70)),
                target_mean: Some(dec!(95)),
                target_median: Some(dec!(92)),
                target_high: Some(dec!(125)),
                recommendation_key: Some("strong_buy".into()),
                recommendation_mean: Some(dec!(1.4)),
                analyst_count: Some(14),
            }),
            thesis: Some(AssetThesis {
                asset_id: a.id(),
                stance: ThesisStance::Bullish,
                conviction: Conviction::High,
                fair_value: Some(dec!(110)),
                body_md: "Oral + SC GLP-1/GIP dual agonist.".into(),
                updated_at: now,
            }),
            ..base_dossier(a, now)
        };
        let md = render_dossier_markdown(&d);
        for s in [
            "# VKTX — VKTX Therapeutics (NASDAQ)",
            "0001607678",
            "$4.70B",
            "Oral + SC GLP-1/GIP dual agonist.",
        ] {
            assert!(md.contains(s));
        }
    }

    #[test]
    fn markdown_dossier_handles_non_usd_currency_table_escaping_and_13f_options() {
        let (a, now, dt) = (
            asset_ccy("ARGX", Currency::Eur),
            Utc::now(),
            ymd(2026, 9, 30),
        );
        let row = |sh: &str, pc, qty: i64, val: i64, wt: Decimal, act| TickerFundOwnershipRow {
            fund_id: TrackedFundId::new(),
            fund_name: sh.into(),
            fund_short_name: sh.into(),
            fund_category: FundCategory::BiotechSpecialist,
            period_of_report: dt,
            filing_date: dt,
            cusip: "04016X101".into(),
            put_call: pc,
            shares: Decimal::from(qty),
            value_usd: Decimal::from(val),
            portfolio_weight_pct: wt,
            pct_of_shares_outstanding: None,
            share_delta: dec!(0),
            share_delta_pct: None,
            action: act,
        };
        let mut dossier = AssetDossier {
            market: Some(DossierMarketSnapshot {
                price: Some(dec!(510.25)),
                currency: Some(Currency::Eur),
                market_cap: Some(dec!(30_500_000_000)),
                ..Default::default()
            }),
            runway: Some(RunwaySummary {
                reporting_currency: "EUR".into(),
                total_cash: Some(dec!(3_200_000_000)),
                net_cash: Some(dec!(3_200_000_000)),
                effective_quarterly_burn: Some(dec!(180_000_000)),
                monthly_burn: Some(dec!(60_000_000)),
                runway_months: Some(dec!(53.3)),
                reported_runway_months: Some(dec!(53.3)),
                anchor_date: Some(dt),
                status: Burning,
                tier: RunwayTier::Healthy,
                period_end_date: Some(dt),
                ..Default::default()
            }),
            catalysts: vec![Catalyst {
                impact: CatalystImpact::High,
                ..catalyst(a.id(), "Phase 3 | CIDP\nReadout", dt)
            }],
            fund_ownership: Some(TickerFundOwnershipSummary {
                holders_count: 2,
                added_or_new_count: 1,
                trimmed_or_exited_count: 0,
                total_tracked_shares: dec!(150000),
                total_tracked_value_usd: dec!(75_000_000),
                total_pct_of_shares_outstanding: None,
                ipo_status: None,
                rows: vec![
                    row(
                        "Baker | Bros",
                        Call,
                        50000,
                        25_000_000,
                        dec!(2.5),
                        FundPositionAction::New,
                    ),
                    row(
                        "RA Cap",
                        Put,
                        10000,
                        5_000_000,
                        dec!(0.5),
                        FundPositionAction::Unchanged,
                    ),
                ],
            }),
            press_releases: vec![PressRelease {
                asset_id: a.id(),
                guid: "pr-pipe".into(),
                source: "Wire | EU".into(),
                title: "Q3 Results |\nUpdate".into(),
                url: Some("https://example.com/pr".into()),
                published_at: now,
                is_material_pr: true,
                fetched_at: now,
            }],
            ..base_dossier(a, now)
        };
        let md = render_dossier_markdown(&dossier);
        for s in [
            "30.50B EUR",
            "3.20B EUR",
            "60.0M EUR/mo (180.0M EUR/Q)",
            "Phase 3 \\| CIDP Readout",
            "Baker \\| Bros",
            "| Fund | Type | Period |",
            "| Baker \\| Bros | CALL |",
            "| RA Cap | PUT |",
        ] {
            assert!(md.contains(s));
        }
        assert!(!md.contains("$30.50B") && !md.contains("- **Net Cash:**"));
        if let Some(ref mut r) = dossier.runway {
            (r.total_debt, r.net_cash) = (Some(dec!(200_000_000)), Some(dec!(3_000_000_000)));
        }
        let md_d = render_dossier_markdown(&dossier);
        assert!(
            md_d.contains("- **Total Debt:** 200.0M EUR")
                && md_d.contains("- **Net Cash:** 3.00B EUR")
        );
    }

    #[test]
    fn renders_targets_and_literature_with_preprint_and_date_fallbacks() {
        let (now, a) = (Utc::now(), asset("KRSB"));
        let d = AssetDossier {
            targets: vec![DossierTargetSummary {
                target_id: BiologicalTargetId::new(),
                hgnc_symbol: "KRAS".into(),
                name: "KRAS proto-oncogene".into(),
                ensembl_id: Some("  ".into()),
                uniprot_id: Some("P01116".into()),
                pathway: Some("MAPK".into()),
                linked_programs: vec!["KRSB-101".into()],
                biology_summary: Some(TargetBiologySummary {
                    genetic_validation_score: Some(dec!(0.4960)),
                    genetic_validation_tier: GeneticValidationTier::Moderate,
                    matched_disease: Some("lung carcinoma".into()),
                    associated_disease_count: 5,
                    tractability_summary: Vec::new(),
                    safety_liability_count: 1,
                    critical_organ_risks: Vec::new(),
                    flags: Vec::new(),
                }),
            }],
            literature: vec![LiteraturePaper {
                id: LiteraturePaperId::new(),
                external_key: "doi:10.1101/2026.01.01".into(),
                asset_id: Some(a.id()),
                program_id: None,
                target_id: None,
                nct_id: None,
                pmid: None,
                pmcid: None,
                doi: Some("10.1101/2026.01.01".into()),
                source: PublicationSource::BioRxiv,
                title: "KRAS Preprint".into(),
                authors: "Smith J".into(),
                journal: Some("bioRxiv".into()),
                pub_year: None,
                published_date: Some(ymd(2026, 2, 15)),
                abstract_text: None,
                cited_by_count: 4,
                is_open_access: true,
                is_preprint: false,
                url: None,
                query_tag: None,
                preclinical_rigor: Some(PreclinicalRigorChecklist {
                    randomized: Some(true),
                    blinded_assessment: Some(true),
                    independent_replication: Some(true),
                    sample_size_justified: Some(true),
                    human_primary_cells_or_pdx: Some(true),
                    dose_response_and_pk_pd: None,
                    peer_reviewed: None,
                    notes: String::new(),
                }),
                created_at: now,
                updated_at: now,
            }],
            ..base_dossier(a, now)
        };
        let md = render_dossier_markdown(&d);
        for s in [
            "| **KRAS** (KRAS proto-oncogene) | P01116 |",
            "moderate (0.49)",
            "| 2026 | bioRxiv | KRAS Preprint | 4 |",
            "A (88.9/100, 6/7)",
        ] {
            assert!(md.contains(s));
        }
    }

    #[test]
    fn renders_phase_7c_readouts_translational_flags_and_fda_labels_cleanly() {
        let (now, a, pid) = (Utc::now(), asset("EVID"), DrugProgramId::new());
        let d = AssetDossier {
            readouts: vec![DossierReadoutSummary {
                nct_id: "NCT05550001".into(),
                program_name: Some("EV-101 | Lead".into()),
                readout: TrialReadout {
                    id: TrialReadoutId::new(),
                    trial_id: ClinicalTrialId::new(),
                    asset_id: a.id(),
                    program_id: Some(pid),
                    title: "Phase 2 Top-Line".into(),
                    readout_date: Some(ymd(2026, 4, 10)),
                    source: ReadoutSource::PressRelease,
                    source_url: None,
                    is_interim: false,
                    primary_endpoint_name: "ACR50".into(),
                    endpoint_type: ReadoutEndpointType::Binary,
                    analysis_population: ReadoutAnalysisPopulation::Itt,
                    effect_size_label: "+25%".into(),
                    hazard_ratio: None,
                    ci_lower: None,
                    ci_upper: None,
                    p_value: Some(dec!(0.002)),
                    p_value_is_nominal: false,
                    alpha_threshold: Some(dec!(0.05)),
                    multiplicity_adjusted: true,
                    primary_endpoint_met: Some(true),
                    arms: Vec::new(),
                    raw_notes: String::new(),
                    created_at: now,
                    updated_at: now,
                },
                audit: ReadoutAuditReport {
                    credibility_score: dec!(90),
                    grade: "A".into(),
                    statistical_verdict: "Statistically Robust".into(),
                    max_dropout_pct: None,
                    dropout_imbalance_pp: None,
                    power_estimate: None,
                    flags: Vec::new(),
                },
            }],
            translational_assessments: vec![DossierTranslationalSummary {
                program_id: pid,
                program_name: "EV-101 | Lead".into(),
                summary: TranslationalScoreSummary {
                    total_score: Some(dec!(72.0)),
                    grade: Some("B".into()),
                    assessed_pillars: 2,
                    pillars: vec![TranslationalPillarDetail {
                        key: TranslationalPillarKey::PkPdEngagement,
                        label: "PK/PD & Target Engagement".into(),
                        score: Some(2),
                        max_score: 5,
                        weight_pct: 25,
                        is_auto_suggested: false,
                        notes: "Line one\nLine two".into(),
                    }],
                    flags: vec!["Weak PK/PD target engagement (≤2/5)".into()],
                },
            }],
            fda_labels: vec![
                FdaDrugLabel {
                    set_id: "s1".into(),
                    generic_name: String::new(),
                    application_number: Some("NDA211675".into()),
                    pharm_class: vec!["JAK Inhibitor".into()],
                    boxed_warning: Some("SERIOUS INFECTIONS".into()),
                    has_boxed_warning: true,
                    is_soc_benchmark: true,
                    ..fda_label(a.id(), pid, "RINVOQ")
                },
                FdaDrugLabel {
                    set_id: "s2".into(),
                    ..fda_label(a.id(), pid, "Methotrexate")
                },
            ],
            ..base_dossier(a, now)
        };
        let md = render_dossier_markdown(&d);
        for s in [
            "### EV-101 | Lead — 72.0/100 (Grade B) (2/5 pillars)",
            "- **PK/PD & Target Engagement:** 2/5 — Line one Line two",
            "- **Flags:** Weak PK/PD target engagement (≤2/5)",
            "| RINVOQ | NDA211675 |",
            "| Methotrexate | — |",
        ] {
            assert!(md.contains(s));
        }
        assert!(!md.contains("RINVOQ (—)") && !md.contains("Methotrexate (methotrexate)"));
    }
}
