//! Pure Markdown renderer for full single-asset research dossiers.

use std::fmt::Write as _;

use rust_decimal::{Decimal, dec};

use crate::domain::alerts::AssetDossier;
use crate::domain::research::RunwayStatus;

/// Render a complete [`AssetDossier`] into a clean, portable Markdown document
/// suitable for local archival or LLM-assisted investment review.
pub fn render_dossier_markdown(dossier: &AssetDossier) -> String {
    let mut out = String::new();
    let asset = &dossier.asset;

    let _ = writeln!(
        out,
        "# {} — {} ({})",
        asset.ticker(),
        asset.name(),
        asset.exchange()
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- **Asset Type:** {:?} | **Currency:** {} | **Yahoo Symbol:** `{}`",
        asset.asset_type(),
        asset.currency(),
        asset.yahoo_symbol().unwrap_or(asset.ticker().as_str())
    );
    if let Some(ref cik) = dossier.sec_cik {
        let _ = writeln!(out, "- **SEC CIK:** `{cik}`");
    }
    if let Some(ref ir) = dossier.ir_rss_url {
        let _ = writeln!(out, "- **Company IR RSS:** {ir}");
    }
    let _ = writeln!(
        out,
        "- **Exported:** {}",
        dossier.generated_at.format("%Y-%m-%d %H:%M UTC")
    );
    let _ = writeln!(out);

    // Market & Wall Street Consensus
    if let Some(ref m) = dossier.market {
        let _ = writeln!(out, "## Market Snapshot & Wall Street Consensus");
        if let Some(price) = m.price {
            let chg = m
                .day_change_pct
                .map(|c| {
                    let sign = if c.is_sign_negative() { "" } else { "+" };
                    format!(" ({sign}{:.2}%)", c)
                })
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "- **Last Price:** {} {}{chg}",
                price.round_dp(2),
                m.currency.unwrap_or(asset.currency())
            );
        }
        if let Some(mcap) = m.market_cap {
            let mcap_ccy = m.currency.unwrap_or(asset.currency());
            let _ = writeln!(
                out,
                "- **Market Cap:** {}",
                fmt_compact_amount(mcap, &mcap_ccy.to_string())
            );
        }
        if m.recommendation_key.is_some() || m.target_mean.is_some() {
            let rec = m.recommendation_key.as_deref().unwrap_or("—");
            let cnt = m
                .analyst_count
                .map(|n| format!(" ({n} analysts)"))
                .unwrap_or_default();
            let _ = writeln!(out, "- **Consensus Rating:** {rec}{cnt}");
            if let Some(mean) = m.target_mean {
                let range = match (m.target_low, m.target_high) {
                    (Some(lo), Some(hi)) => {
                        format!(" (Range: {} – {})", lo.round_dp(2), hi.round_dp(2))
                    }
                    _ => String::new(),
                };
                let _ = writeln!(
                    out,
                    "- **Consensus Price Target:** {}{range}",
                    mean.round_dp(2)
                );
            }
        }
        let _ = writeln!(out);
    }

    // Living Thesis
    let _ = writeln!(out, "## Living Thesis");
    if let Some(ref thesis) = dossier.thesis {
        let fv = thesis
            .fair_value
            .map(|v| format!("{} {}", v.round_dp(2), asset.currency()))
            .unwrap_or_else(|| "—".into());
        let _ = writeln!(
            out,
            "- **Stance:** `{}` | **Conviction:** `{}` | **Personal Fair Value:** {}",
            thesis.stance, thesis.conviction, fv
        );
        let _ = writeln!(
            out,
            "- **Last Updated:** {}",
            thesis.updated_at.format("%Y-%m-%d")
        );
        let _ = writeln!(out);
        if !thesis.body_md.trim().is_empty() {
            let _ = writeln!(out, "{}", thesis.body_md.trim());
            let _ = writeln!(out);
        }
    } else {
        let _ = writeln!(out, "_No living thesis recorded yet._\n");
    }

    // Per-Bank Analyst Ratings
    if !dossier.analyst_ratings.is_empty() {
        let _ = writeln!(out, "## Investment Bank Ratings & Price Targets");
        let _ = writeln!(out, "| Date | Firm | Rating | Action | Target | Prior |");
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | ---: | ---: |");
        for r in &dossier.analyst_ratings {
            let pt = r
                .price_target
                .map(|v| v.round_dp(2).to_string())
                .unwrap_or_else(|| "—".into());
            let prior = r
                .prior_price_target
                .map(|v| v.round_dp(2).to_string())
                .unwrap_or_else(|| "—".into());
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} |",
                r.rating_date,
                md_cell(&r.firm),
                md_cell(&r.rating),
                r.action,
                pt,
                prior
            );
        }
        let _ = writeln!(out);
    }

    // Cash Runway & Dilution
    if let Some(ref runway) = dossier.runway {
        let _ = writeln!(out, "## Cash Runway & Dilution");
        let cash = runway
            .total_cash
            .map(|c| fmt_compact_amount(c, &runway.reporting_currency))
            .unwrap_or_else(|| "—".into());
        let burn = runway
            .monthly_burn
            .map(|m| {
                format!(
                    "{}/mo ({}/Q)",
                    fmt_compact_amount(m, &runway.reporting_currency),
                    fmt_compact_amount(m * dec!(3), &runway.reporting_currency)
                )
            })
            .unwrap_or_else(|| "—".into());
        let months = match runway.status {
            RunwayStatus::CashFlowPositive => "Cash-flow positive".into(),
            RunwayStatus::Burning => match (
                runway.runway_months,
                runway.reported_runway_months,
                runway.anchor_date,
                runway.elapsed_months,
            ) {
                (Some(rem), Some(rep), Some(anchor), Some(_)) if rem != rep => {
                    format!("{rem:.1} months est. ({rep:.1}m as of {anchor})")
                }
                (Some(rem), _, _, _) => format!("{rem:.1} months"),
                (None, _, _, _) => "—".into(),
            },
            RunwayStatus::Unknown => "Unknown".into(),
        };
        let _ = writeln!(out, "- **Total Cash:** {cash}");
        if let Some(debt) = runway.total_debt {
            let debt_str = format!(
                "{}{}",
                fmt_compact_amount(debt, &runway.reporting_currency),
                if runway.debt_is_override {
                    " (override)"
                } else {
                    ""
                }
            );
            let _ = writeln!(out, "- **Total Debt:** {debt_str}");
            if let Some(net) = runway.net_cash {
                let _ = writeln!(
                    out,
                    "- **Net Cash:** {}",
                    fmt_compact_amount(net, &runway.reporting_currency)
                );
            }
        }
        let _ = writeln!(out, "- **Operating Burn:** {burn}");
        let _ = writeln!(out, "- **Runway:** {months} (`{:?}`)", runway.tier);
        if let Some(d) = runway.cash_out_date {
            let _ = writeln!(out, "- **Projected Cash-Out Date:** {d}");
        }
        if let Some(d1) = runway.dilution_1y_pct {
            let _ = writeln!(out, "- **1Y Share Dilution:** {:.1}%", d1);
        }
        if let Some(d3) = runway.dilution_3y_pct {
            let _ = writeln!(out, "- **3Y Share Dilution:** {:.1}%", d3);
        }
        if let Some(ref fin) = dossier.biotech_financials {
            if let Some(ref note) = fin.stated_runway_note {
                let _ = writeln!(out, "- **Management Stated Runway:** {note}");
            }
            if let Some(ref shelf) = fin.shelf_atm_notes {
                let _ = writeln!(out, "- **Shelf / ATM Notes:** {shelf}");
            }
        }
        let _ = writeln!(out);
    }

    // Drug Pipeline & rNPV-lite
    if !dossier.programs.is_empty() {
        let val_by_prog: std::collections::HashMap<_, _> = dossier
            .pipeline_valuation
            .as_ref()
            .map(|pv| pv.programs.iter().map(|v| (v.program_id, v)).collect())
            .unwrap_or_default();
        let _ = writeln!(out, "## Drug Pipeline & rNPV-lite");
        let _ = writeln!(
            out,
            "| Program | Stage | Modality | Indication | Partner | Peak Sales ($) | Manual PoS | Evidence PoS |"
        );
        let _ = writeln!(
            out,
            "| :--- | :--- | :--- | :--- | :--- | ---: | ---: | ---: |"
        );
        for p in &dossier.programs {
            let lead = if p.is_lead { " (Lead)" } else { "" };
            let ps = p
                .peak_sales_usd
                .map(fmt_compact_money)
                .unwrap_or_else(|| "—".into());
            let pos = p
                .probability_of_success
                .map(|v| format!("{}%", v.round_dp(0)))
                .unwrap_or_else(|| "—".into());
            let ev_pos = val_by_prog
                .get(&p.id)
                .and_then(|v| v.evidence_pos_pct)
                .map(|v| format!("{}%", v.round_dp(1)))
                .unwrap_or_else(|| "—".into());
            let _ = writeln!(
                out,
                "| {}{} | {} | {} | {} | {} | {} | {} | {} |",
                md_cell(&p.name),
                lead,
                p.stage,
                p.modality,
                md_cell(&p.indication),
                md_cell(p.partner_name.as_deref().unwrap_or("")),
                ps,
                pos,
                ev_pos
            );
        }
        if let Some(ref pv) = dossier.pipeline_valuation {
            let _ = writeln!(out);
            if let Some(peak) = pv.total_risk_adjusted_peak_sales_usd {
                let _ = writeln!(
                    out,
                    "- **Total Risk-Adjusted Peak Sales (Manual PoS):** {}",
                    fmt_compact_money(peak)
                );
            }
            if let Some(val) = pv.total_pipeline_value_usd {
                let _ = writeln!(
                    out,
                    "- **Estimated Pipeline Value (Manual rNPV-lite):** {}",
                    fmt_compact_money(val)
                );
            }
            if let Some(ratio) = pv.pipeline_to_ev_ratio {
                let _ = writeln!(out, "- **Pipeline Value / EV (Manual):** {:.2}x", ratio);
            }
            if let Some(ev_peak) = pv.evidence_total_risk_adjusted_peak_sales_usd {
                let _ = writeln!(
                    out,
                    "- **Total Risk-Adjusted Peak Sales (Evidence PoS):** {}",
                    fmt_compact_money(ev_peak)
                );
            }
            if let Some(ev_val) = pv.evidence_total_pipeline_value_usd {
                let ratio_str = pv
                    .evidence_pipeline_to_ev_ratio
                    .map(|r| format!(" ({:.2}x EV)", r))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "- **Evidence-Anchored Pipeline Value:** {}{}",
                    fmt_compact_money(ev_val),
                    ratio_str
                );
            }
        }
        let _ = writeln!(out);
    }

    // Clinical Readouts & Statistical Audit (Phase 7C)
    if !dossier.readouts.is_empty() {
        let _ = writeln!(out, "## Clinical Readouts & Statistical Audit");
        let _ = writeln!(
            out,
            "| NCT | Readout | Endpoint | p-value | Verdict | Audit Grade | Flags |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | ---: | :--- | :---: | :--- |");
        for item in &dossier.readouts {
            let r = &item.readout;
            let a = &item.audit;
            let p_str = match r.p_value {
                Some(p) if r.p_value_is_nominal => format!("{p} (nominal)"),
                Some(p) => p.to_string(),
                None => "—".into(),
            };
            let flags_str = if a.flags.is_empty() {
                "None".to_string()
            } else {
                a.flags
                    .iter()
                    .map(|f| f.title.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} ({}/100) | {} |",
                md_cell(&item.nct_id),
                md_cell(&r.title),
                md_cell(&r.primary_endpoint_name),
                md_cell(&p_str),
                md_cell(&a.statistical_verdict),
                a.grade,
                a.credibility_score.round_dp(0),
                md_cell(&flags_str)
            );
        }
        let _ = writeln!(out);
    }

    // Translational Fidelity Matrix (Phase 7C)
    if !dossier.translational_assessments.is_empty() {
        let _ = writeln!(out, "## Translational Fidelity Matrix");
        for tr in &dossier.translational_assessments {
            let score_label = tr
                .summary
                .total_score
                .map(|s| {
                    format!(
                        "{s}/100 (Grade {})",
                        tr.summary.grade.as_deref().unwrap_or("—")
                    )
                })
                .unwrap_or_else(|| "Unscored".into());
            let heading_name = tr
                .program_name
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(
                out,
                "### {} — {} ({}/5 pillars)",
                heading_name, score_label, tr.summary.assessed_pillars
            );
            for pillar in &tr.summary.pillars {
                let s = pillar
                    .score
                    .map(|v| format!("{v}/{}", pillar.max_score))
                    .unwrap_or_else(|| "—".into());
                let auto_tag = if pillar.is_auto_suggested {
                    " *(auto)*"
                } else {
                    ""
                };
                let cleaned_note = pillar
                    .notes
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let note = if cleaned_note.is_empty() {
                    String::new()
                } else {
                    format!(" — {cleaned_note}")
                };
                let _ = writeln!(out, "- **{}:** {}{}{}", pillar.label, s, auto_tag, note);
            }
            if !tr.summary.flags.is_empty() {
                let _ = writeln!(out, "- **Flags:** {}", tr.summary.flags.join("; "));
            }
            let _ = writeln!(out);
        }
    }

    // FDA Class Safety & Standard of Care Labels (Phase 7C)
    if !dossier.fda_labels.is_empty() {
        let _ = writeln!(out, "## FDA Class Safety & Standard of Care Labels");
        let _ = writeln!(
            out,
            "| Drug | Application | Role | Boxed Warning | Pharm Class |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- |");
        for l in &dossier.fda_labels {
            let role = if l.is_soc_benchmark {
                "SoC Benchmark"
            } else {
                "Class Comparator"
            };
            let box_str = if l.has_boxed_warning {
                "YES — Boxed Warning"
            } else {
                "None"
            };
            let brand = l.brand_name.trim();
            let generic = l.generic_name.trim();
            let drug_display = if generic.is_empty() || generic.eq_ignore_ascii_case(brand) {
                brand.to_string()
            } else if brand.is_empty() {
                generic.to_string()
            } else {
                format!("{brand} ({generic})")
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                md_cell(&drug_display),
                md_cell(l.application_number.as_deref().unwrap_or("")),
                role,
                box_str,
                md_cell(&l.pharm_class.join(", "))
            );
        }
        let _ = writeln!(out);
    }

    // Operational Distress Convergence (Phase 8A)
    if !dossier.operational_convergence.is_empty() {
        let _ = writeln!(out, "## Operational Distress Convergence");
        for cluster in &dossier.operational_convergence {
            let _ = writeln!(
                out,
                "- **[{}]** {} ({} to {}): {}",
                cluster.severity.as_str().to_uppercase(),
                cluster.title,
                cluster.window_start,
                cluster.window_end,
                cluster.summary
            );
            for sig in &cluster.signals {
                let _ = writeln!(out, "  - `{}` ({}): {}", sig.source, sig.date, sig.summary);
            }
        }
        let _ = writeln!(out);
    }

    // Pre-Catalyst Kill-Switch TPP Rubrics (Phase 8A)
    if !dossier.catalyst_rubrics.is_empty() {
        let _ = writeln!(out, "## Pre-Catalyst Kill-Switch TPP Rubrics");
        let _ = writeln!(
            out,
            "| Catalyst | Verdict | Hurdles | Locked PoS (Man / Ev) | Goalpost Drift |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- |");
        for item in &dossier.catalyst_rubrics {
            let r = &item.rubric;
            let mut hurdles = Vec::new();
            if let Some(v) = r.min_delta_pp {
                hurdles.push(format!("Δ>={v}"));
            }
            if let Some(v) = r.max_hr {
                hurdles.push(format!("HR<={v}"));
            }
            if let Some(v) = r.max_p_value {
                hurdles.push(format!("p<={v}"));
            }
            if r.require_itt {
                hurdles.push("ITT".into());
            }
            if let Some(v) = r.max_sae_rate_pct {
                hurdles.push(format!("SAE<={v}%"));
            }
            if let Some(v) = r.max_ae_discontinuation_pct {
                hurdles.push(format!("AE-disc<={v}%"));
            }
            let pos_str = format!(
                "{} / {}",
                r.locked_manual_pos_pct
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "—".into()),
                r.locked_evidence_pos_pct
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "—".into()),
            );
            let drift_str = if item.evaluation.goalpost_drift_detected {
                format!("DRIFT ({})", item.evaluation.drift_reasons.len())
            } else {
                "Clean".into()
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                md_cell(&item.catalyst_title),
                item.evaluation.verdict.label(),
                md_cell(&hurdles.join(", ")),
                pos_str,
                drift_str
            );
        }
        let _ = writeln!(out);
    }

    // Biological Targets & Validation
    if !dossier.targets.is_empty() {
        let _ = writeln!(out, "## Biological Targets & Validation");
        let _ = writeln!(
            out,
            "| Target | Ensembl / UniProt | Pathway | Linked Programs | Genetic Validation | Safety Liabilities |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- | ---: |");
        for tgt in &dossier.targets {
            let id_parts: Vec<&str> = [tgt.ensembl_id.as_deref(), tgt.uniprot_id.as_deref()]
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let ids = if id_parts.is_empty() {
                "—".into()
            } else {
                id_parts.join(" / ")
            };
            let gen_str = tgt
                .biology_summary
                .as_ref()
                .map(|s| match s.genetic_validation_score {
                    Some(sc) => format!(
                        "{} ({})",
                        s.genetic_validation_tier,
                        crate::engine::target_biology::format_genetic_score(sc)
                    ),
                    None => s.genetic_validation_tier.to_string(),
                })
                .unwrap_or_else(|| "Unsynced".into());
            let safety_str = tgt
                .biology_summary
                .as_ref()
                .map(|s| s.safety_liability_count.to_string())
                .unwrap_or_else(|| "—".into());
            let _ = writeln!(
                out,
                "| **{}** ({}) | {} | {} | {} | {} | {} |",
                md_cell(&tgt.hgnc_symbol),
                md_cell(&tgt.name),
                md_cell(&ids),
                md_cell(tgt.pathway.as_deref().unwrap_or("—")),
                md_cell(&tgt.linked_programs.join(", ")),
                md_cell(&gen_str),
                safety_str,
            );
        }
        let _ = writeln!(out);
    }

    // Literature & Preclinical Evidence
    if !dossier.literature.is_empty() {
        let _ = writeln!(out, "## Literature & Preclinical Evidence");
        let _ = writeln!(
            out,
            "| Year | Source | Title | Citations | Preclinical Rigor |"
        );
        let _ = writeln!(out, "| ---: | :--- | :--- | ---: | :--- |");
        for paper in &dossier.literature {
            let year = paper
                .pub_year
                .or_else(|| paper.published_date.map(|d| chrono::Datelike::year(&d)))
                .map(|y| y.to_string())
                .unwrap_or_else(|| "—".into());
            let rigor = paper
                .preclinical_rigor
                .as_ref()
                .and_then(|c| {
                    crate::engine::target_biology::score_preclinical_rigor(
                        c,
                        paper.effective_is_preprint(),
                    )
                })
                .map(|r| {
                    format!(
                        "{} ({:.1}/100, {}/{})",
                        r.grade, r.score, r.evaluated_count, r.total_criteria
                    )
                })
                .unwrap_or_else(|| "—".into());
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                year,
                paper.source.label(),
                md_cell(&paper.title),
                paper.cited_by_count,
                md_cell(&rigor),
            );
        }
        let _ = writeln!(out);
    }

    // Clinical Trials
    if !dossier.trials.is_empty() {
        let _ = writeln!(out, "## Tracked Clinical Trials");
        let _ = writeln!(
            out,
            "| NCT ID | Phase | Status | Rigor | Primary Completion | Primary Endpoint / Title |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- | :--- |");
        for t in &dossier.trials {
            let pc = t
                .primary_completion_date
                .map(|d| d.to_string())
                .unwrap_or_else(|| "—".into());
            let rigor_str = crate::engine::trial_analysis::score_trial_design(t)
                .map(|r| format!("{} ({}/100)", r.grade, r.total.round_dp(0)))
                .unwrap_or_else(|| "—".into());
            let mut desc = t.brief_title.clone();
            if let Some(proto) = &t.protocol {
                if let Some(first_ep) = proto.primary_outcomes.first() {
                    desc.push_str(&format!(" — Primary: {}", first_ep.measure));
                }
                if let Some(why) = &proto.why_stopped {
                    desc.push_str(&format!(" [STOPPED: {why}]"));
                }
                if proto.has_results {
                    desc.push_str(" [Results Posted]");
                }
            }
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} |",
                md_cell(&t.nct_id),
                md_cell(&t.phase),
                md_cell(&t.overall_status),
                md_cell(&rigor_str),
                pc,
                md_cell(&desc)
            );
        }
        let _ = writeln!(out);
    }

    // Catalysts
    if !dossier.catalysts.is_empty() {
        let _ = writeln!(out, "## Catalysts");
        let _ = writeln!(out, "| Date | Title | Type | Impact | Outcome |");
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- |");
        for c in &dossier.catalysts {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                md_cell(&c.date_label),
                md_cell(&c.title),
                c.catalyst_type,
                c.impact,
                c.outcome
            );
        }
        let _ = writeln!(out);
    }

    // Tracked Hedge Fund Ownership
    if let Some(ref fo) = dossier.fund_ownership
        && !fo.rows.is_empty()
    {
        let _ = writeln!(out, "## Tracked Specialist Hedge Fund Ownership");
        let _ = writeln!(
            out,
            "- **Consensus:** {} tracked fund(s) holding ({} new/added last quarter)",
            fo.holders_count, fo.added_or_new_count
        );
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| Fund | Type | Period | Shares | Value ($) | % of Fund | Action |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | ---: | ---: | ---: | :--- |");
        for h in &fo.rows {
            let fund_label = if h.fund_short_name.trim().is_empty() {
                h.fund_name.as_str()
            } else {
                h.fund_short_name.as_str()
            };
            let leg = match h.put_call {
                crate::domain::funds::PutCall::Equity => "Equity",
                crate::domain::funds::PutCall::Call => "CALL",
                crate::domain::funds::PutCall::Put => "PUT",
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {:.2}% | {} |",
                md_cell(fund_label),
                leg,
                h.period_of_report,
                h.shares,
                fmt_compact_money(h.value_usd),
                h.portfolio_weight_pct,
                h.action
            );
        }
        let _ = writeln!(out);
    }

    // Recent SEC Filings
    if !dossier.filings.is_empty() {
        let _ = writeln!(out, "## Recent SEC Filings");
        for f in dossier.filings.iter().take(15) {
            let desc = f.description.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "- **{}** `{}` ({}) — {} [SEC]({})",
                f.filing_date, f.form_type, f.category, desc, f.sec_url
            );
        }
        let _ = writeln!(out);
    }

    // Recent Press Releases
    if !dossier.press_releases.is_empty() {
        let _ = writeln!(out, "## Recent Press Releases");
        for pr in dossier.press_releases.iter().take(15) {
            let badge = if pr.is_material_pr {
                " **[MATERIAL]**"
            } else {
                ""
            };
            let link = pr
                .url
                .as_deref()
                .map(|u| format!(" ([link]({u}))"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "- **{}** ({}){} — {}{link}",
                pr.published_at.format("%Y-%m-%d"),
                pr.source,
                badge,
                pr.title
            );
        }
        let _ = writeln!(out);
    }

    // Research Journal Notes
    if !dossier.notes.is_empty() {
        let _ = writeln!(out, "## Research Journal");
        for n in &dossier.notes {
            let _ = writeln!(out, "### {} — {} (`{}`)", n.note_date, n.title, n.category);
            if !n.body_md.trim().is_empty() {
                let _ = writeln!(out, "\n{}", n.body_md.trim());
            }
            let _ = writeln!(out);
        }
    }

    out
}

fn md_cell(raw: &str) -> String {
    let cleaned = raw.replace("\r\n", " ").replace(['\n', '\r'], " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "—".to_string()
    } else {
        trimmed.replace('|', "\\|")
    }
}

fn fmt_compact_amount(v: Decimal, currency: &str) -> String {
    if currency.eq_ignore_ascii_case("USD") {
        fmt_compact_money(v)
    } else {
        let abs = v.abs();
        let sign = if v.is_sign_negative() { "-" } else { "" };
        if abs >= dec!(1_000_000_000) {
            format!("{sign}{:.2}B {currency}", abs / dec!(1_000_000_000))
        } else if abs >= dec!(1_000_000) {
            format!("{sign}{:.1}M {currency}", abs / dec!(1_000_000))
        } else if abs >= dec!(1_000) {
            format!("{sign}{:.1}K {currency}", abs / dec!(1_000))
        } else {
            format!("{sign}{:.2} {currency}", abs)
        }
    }
}

fn fmt_compact_money(v: Decimal) -> String {
    let abs = v.abs();
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if abs >= dec!(1_000_000_000) {
        format!("{sign}${:.2}B", abs / dec!(1_000_000_000))
    } else if abs >= dec!(1_000_000) {
        format!("{sign}${:.1}M", abs / dec!(1_000_000))
    } else if abs >= dec!(1_000) {
        format!("{sign}${:.1}K", abs / dec!(1_000))
    } else {
        format!("{sign}${:.2}", abs)
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::alerts::DossierMarketSnapshot;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
    use crate::domain::research::{AssetThesis, Conviction, ThesisStance};

    #[test]
    fn renders_complete_markdown_dossier() {
        let asset = Asset::new(
            Ticker::new("VKTX"),
            "Viking Therapeutics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let now = Utc::now();
        let dossier = AssetDossier {
            generated_at: now,
            asset: asset.clone(),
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
                asset_id: asset.id(),
                stance: ThesisStance::Bullish,
                conviction: Conviction::High,
                fair_value: Some(dec!(110)),
                body_md: "Oral + SC GLP-1/GIP dual agonist.".into(),
                updated_at: now,
            }),
            notes: Vec::new(),
            analyst_ratings: Vec::new(),
            biotech_financials: None,
            runway: None,
            programs: Vec::new(),
            pipeline_valuation: None,
            trials: Vec::new(),
            catalysts: Vec::new(),
            fund_ownership: None,
            filings: Vec::new(),
            press_releases: Vec::new(),
            targets: Vec::new(),
            literature: Vec::new(),
            readouts: Vec::new(),
            translational_assessments: Vec::new(),
            fda_labels: Vec::new(),
            catalyst_rubrics: Vec::new(),
            operational_convergence: Vec::new(),
        };

        let md = render_dossier_markdown(&dossier);
        assert!(md.contains("# VKTX — Viking Therapeutics (NASDAQ)"));
        assert!(md.contains("0001607678"));
        assert!(md.contains("$4.70B"));
        assert!(md.contains("Oral + SC GLP-1/GIP dual agonist."));
    }

    #[test]
    fn markdown_dossier_handles_non_usd_currency_table_escaping_and_13f_options() {
        use chrono::NaiveDate;

        use crate::domain::alerts::PressRelease;
        use crate::domain::funds::{
            FundCategory, FundPositionAction, PutCall, TickerFundOwnershipRow,
            TickerFundOwnershipSummary,
        };
        use crate::domain::research::{
            Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision, RunwaySummary,
            RunwayTier,
        };
        use crate::ids::{CatalystId, TrackedFundId};

        let asset = Asset::new(
            Ticker::new("ARGX"),
            "argenx SE",
            "EBR",
            Currency::Eur,
            AssetType::Stock,
        );
        let now = Utc::now();
        let d = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();
        let dossier = AssetDossier {
            generated_at: now,
            asset: asset.clone(),
            sec_cik: None,
            ir_rss_url: None,
            market: Some(DossierMarketSnapshot {
                price: Some(dec!(510.25)),
                currency: Some(Currency::Eur),
                day_change_pct: None,
                market_cap: Some(dec!(30_500_000_000)),
                ..DossierMarketSnapshot::default()
            }),
            thesis: None,
            notes: Vec::new(),
            analyst_ratings: Vec::new(),
            biotech_financials: None,
            runway: Some(RunwaySummary {
                reporting_currency: "EUR".into(),
                total_cash: Some(dec!(3_200_000_000)),
                cash_is_override: false,
                total_debt: None,
                debt_is_override: false,
                net_cash: Some(dec!(3_200_000_000)),
                effective_quarterly_burn: Some(dec!(180_000_000)),
                burn_is_override: false,
                monthly_burn: Some(dec!(60_000_000)),
                runway_months: Some(dec!(53.3)),
                reported_runway_months: Some(dec!(53.3)),
                anchor_date: Some(d),
                elapsed_months: None,
                cash_out_date: None,
                status: RunwayStatus::Burning,
                tier: RunwayTier::Healthy,
                dilution_1y_pct: None,
                dilution_3y_pct: None,
                period_end_date: Some(d),
                rd_expense_ttm: None,
                shares_outstanding: None,
            }),
            programs: Vec::new(),
            pipeline_valuation: None,
            trials: Vec::new(),
            catalysts: vec![Catalyst {
                id: CatalystId::new(),
                asset_id: asset.id(),
                program_id: None,
                trial_id: None,
                title: "Phase 3 | CIDP\nReadout".into(),
                catalyst_type: CatalystType::Phase3Readout,
                date_precision: DatePrecision::Exact,
                target_date: d,
                date_label: "2026-09-30".into(),
                impact: CatalystImpact::High,
                outcome: CatalystOutcome::Upcoming,
                outcome_notes: String::new(),
                source: "manual".into(),
                external_id: None,
                notes: String::new(),
                created_at: now,
                updated_at: now,
            }],
            fund_ownership: Some(TickerFundOwnershipSummary {
                holders_count: 2,
                added_or_new_count: 1,
                trimmed_or_exited_count: 0,
                total_tracked_shares: dec!(150000),
                total_tracked_value_usd: dec!(75_000_000),
                total_pct_of_shares_outstanding: None,
                rows: vec![
                    TickerFundOwnershipRow {
                        fund_id: TrackedFundId::new(),
                        fund_name: "Baker Bros Advisors".into(),
                        fund_short_name: "Baker | Bros".into(),
                        fund_category: FundCategory::BiotechSpecialist,
                        period_of_report: d,
                        filing_date: d,
                        cusip: "04016X101".into(),
                        put_call: PutCall::Call,
                        shares: dec!(50000),
                        value_usd: dec!(25_000_000),
                        portfolio_weight_pct: dec!(2.5),
                        pct_of_shares_outstanding: None,
                        share_delta: dec!(50000),
                        share_delta_pct: None,
                        action: FundPositionAction::New,
                    },
                    TickerFundOwnershipRow {
                        fund_id: TrackedFundId::new(),
                        fund_name: "RA Capital".into(),
                        fund_short_name: "RA Cap".into(),
                        fund_category: FundCategory::BiotechSpecialist,
                        period_of_report: d,
                        filing_date: d,
                        cusip: "04016X101".into(),
                        put_call: PutCall::Put,
                        shares: dec!(10000),
                        value_usd: dec!(5_000_000),
                        portfolio_weight_pct: dec!(0.5),
                        pct_of_shares_outstanding: None,
                        share_delta: dec!(0),
                        share_delta_pct: None,
                        action: FundPositionAction::Unchanged,
                    },
                ],
            }),
            filings: Vec::new(),
            press_releases: vec![PressRelease {
                asset_id: asset.id(),
                guid: "pr-pipe".into(),
                source: "Wire | EU".into(),
                title: "Q3 Results |\nUpdate".into(),
                url: Some("https://example.com/pr".into()),
                published_at: now,
                is_material_pr: true,
                fetched_at: now,
            }],
            targets: Vec::new(),
            literature: Vec::new(),
            readouts: Vec::new(),
            translational_assessments: Vec::new(),
            fda_labels: Vec::new(),
            catalyst_rubrics: Vec::new(),
            operational_convergence: Vec::new(),
        };

        let md = render_dossier_markdown(&dossier);
        // Non-USD amounts use currency code instead of "$"
        assert!(md.contains("30.50B EUR"));
        assert!(!md.contains("$30.50B"));
        assert!(md.contains("3.20B EUR"));
        assert!(md.contains("60.0M EUR/mo (180.0M EUR/Q)"));
        // Pipe and newline characters inside Markdown table cells are escaped
        assert!(md.contains("Phase 3 \\| CIDP Readout"));
        assert!(md.contains("Baker \\| Bros"));
        // Net Cash is omitted when total_debt is None to avoid duplicating Total Cash
        assert!(!md.contains("- **Net Cash:**"));
        // 13F options Type column renders CALL and PUT
        assert!(md.contains("| Fund | Type | Period |"));
        assert!(md.contains("| Baker \\| Bros | CALL |"));
        assert!(md.contains("| RA Cap | PUT |"));

        // When total_debt is present, Net Cash is rendered right beneath Total Debt
        let mut with_debt = dossier;
        if let Some(ref mut r) = with_debt.runway {
            r.total_debt = Some(dec!(200_000_000));
            r.net_cash = Some(dec!(3_000_000_000));
        }
        let md_with_debt = render_dossier_markdown(&with_debt);
        assert!(md_with_debt.contains("- **Total Debt:** 200.0M EUR"));
        assert!(md_with_debt.contains("- **Net Cash:** 3.00B EUR"));
    }

    #[test]
    fn renders_targets_and_literature_with_preprint_and_date_fallbacks() {
        use chrono::NaiveDate;

        use crate::domain::target_biology::{
            DossierTargetSummary, GeneticValidationTier, LiteraturePaper,
            PreclinicalRigorChecklist, PublicationSource, TargetBiologySummary,
        };
        use crate::ids::{BiologicalTargetId, LiteraturePaperId};

        let now = Utc::now();
        let asset = Asset::new(
            Ticker::new("KRSB"),
            "KRAS Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let dossier = AssetDossier {
            asset: asset.clone(),
            generated_at: now,
            sec_cik: None,
            ir_rss_url: None,
            market: None,
            thesis: None,
            notes: Vec::new(),
            analyst_ratings: Vec::new(),
            biotech_financials: None,
            runway: None,
            programs: Vec::new(),
            pipeline_valuation: None,
            trials: Vec::new(),
            catalysts: Vec::new(),
            fund_ownership: None,
            filings: Vec::new(),
            press_releases: Vec::new(),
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
                asset_id: Some(asset.id()),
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
                published_date: Some(NaiveDate::from_ymd_opt(2026, 2, 15).unwrap()),
                abstract_text: None,
                cited_by_count: 4,
                is_open_access: true,
                // Deliberately false to verify effective_is_preprint() catches BioRxiv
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
            readouts: Vec::new(),
            translational_assessments: Vec::new(),
            fda_labels: Vec::new(),
            catalyst_rubrics: Vec::new(),
            operational_convergence: Vec::new(),
        };

        let md = render_dossier_markdown(&dossier);
        // Blank ensembl_id omitted (no leading " / ")
        assert!(md.contains("| **KRAS** (KRAS proto-oncogene) | P01116 |"));
        // Moderate 0.4960 does not round up to 0.50
        assert!(md.contains("moderate (0.49)"));
        // pub_year falls back to published_date year (2026)
        assert!(md.contains("| 2026 | bioRxiv | KRAS Preprint | 4 |"));
        // BioRxiv inferred peer_reviewed = false -> 80/90 = 88.9 -> A (88.9/100, 6/7)
        assert!(md.contains("A (88.9/100, 6/7)"));
    }

    #[test]
    fn renders_phase_7c_readouts_translational_flags_and_fda_labels_cleanly() {
        use crate::domain::clinical_evidence::{
            DossierReadoutSummary, DossierTranslationalSummary, FdaDrugLabel,
            ReadoutAnalysisPopulation, ReadoutAuditReport, ReadoutEndpointType, ReadoutSource,
            TranslationalPillarDetail, TranslationalPillarKey, TranslationalScoreSummary,
            TrialReadout,
        };
        use crate::ids::{ClinicalTrialId, DrugProgramId, FdaLabelId, TrialReadoutId};
        use chrono::NaiveDate;

        let now = Utc::now();
        let asset = Asset::new(
            Ticker::new("EVID"),
            "Evidence Bio",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        let prog_id = DrugProgramId::new();
        let dossier = AssetDossier {
            generated_at: now,
            asset: asset.clone(),
            sec_cik: None,
            ir_rss_url: None,
            market: None,
            thesis: None,
            notes: Vec::new(),
            analyst_ratings: Vec::new(),
            biotech_financials: None,
            runway: None,
            programs: Vec::new(),
            pipeline_valuation: None,
            trials: Vec::new(),
            catalysts: Vec::new(),
            fund_ownership: None,
            filings: Vec::new(),
            press_releases: Vec::new(),
            targets: Vec::new(),
            literature: Vec::new(),
            readouts: vec![DossierReadoutSummary {
                nct_id: "NCT05550001".into(),
                program_name: Some("EV-101 | Lead".into()),
                readout: TrialReadout {
                    id: TrialReadoutId::new(),
                    trial_id: ClinicalTrialId::new(),
                    asset_id: asset.id(),
                    program_id: Some(prog_id),
                    title: "Phase 2 Top-Line".into(),
                    readout_date: Some(NaiveDate::from_ymd_opt(2026, 4, 10).unwrap()),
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
                program_id: prog_id,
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
                    id: FdaLabelId::new(),
                    program_id: prog_id,
                    asset_id: asset.id(),
                    set_id: "s1".into(),
                    brand_name: "RINVOQ".into(),
                    generic_name: String::new(),
                    manufacturer: None,
                    application_number: Some("NDA211675".into()),
                    pharm_class: vec!["JAK Inhibitor".into()],
                    route: Vec::new(),
                    indications_and_usage: None,
                    boxed_warning: Some("SERIOUS INFECTIONS".into()),
                    has_boxed_warning: true,
                    warnings_and_cautions: None,
                    adverse_reactions_summary: None,
                    clinical_pharmacology: None,
                    clinical_studies: None,
                    dosage_and_administration: None,
                    effective_time: None,
                    is_soc_benchmark: true,
                    notes: String::new(),
                    fetched_at: now,
                    created_at: now,
                    updated_at: now,
                },
                FdaDrugLabel {
                    id: FdaLabelId::new(),
                    program_id: prog_id,
                    asset_id: asset.id(),
                    set_id: "s2".into(),
                    brand_name: "Methotrexate".into(),
                    generic_name: "methotrexate".into(),
                    manufacturer: None,
                    application_number: None,
                    pharm_class: Vec::new(),
                    route: Vec::new(),
                    indications_and_usage: None,
                    boxed_warning: None,
                    has_boxed_warning: false,
                    warnings_and_cautions: None,
                    adverse_reactions_summary: None,
                    clinical_pharmacology: None,
                    clinical_studies: None,
                    dosage_and_administration: None,
                    effective_time: None,
                    is_soc_benchmark: false,
                    notes: String::new(),
                    fetched_at: now,
                    created_at: now,
                    updated_at: now,
                },
            ],
            catalyst_rubrics: Vec::new(),
            operational_convergence: Vec::new(),
        };

        let md = render_dossier_markdown(&dossier);
        // Heading must NOT escape '|' as '\|'
        assert!(md.contains("### EV-101 | Lead — 72.0/100 (Grade B) (2/5 pillars)"));
        // Multi-line note collapsed to single line
        assert!(md.contains("- **PK/PD & Target Engagement:** 2/5 — Line one Line two"));
        // Translational flags included
        assert!(md.contains("- **Flags:** Weak PK/PD target engagement (≤2/5)"));
        // FDA drug column omits empty "(—)" and duplicate "(methotrexate)"
        assert!(md.contains("| RINVOQ | NDA211675 |"));
        assert!(md.contains("| Methotrexate | — |"));
        assert!(!md.contains("RINVOQ (—)"));
        assert!(!md.contains("Methotrexate (methotrexate)"));
    }
}
