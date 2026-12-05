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
            let _ = writeln!(out, "- **Market Cap:** {}", fmt_compact_money(mcap));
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
                r.rating_date, r.firm, r.rating, r.action, pt, prior
            );
        }
        let _ = writeln!(out);
    }

    // Cash Runway & Dilution
    if let Some(ref runway) = dossier.runway {
        let _ = writeln!(out, "## Cash Runway & Dilution");
        let cash = runway
            .total_cash
            .map(|c| format!("{} {}", fmt_compact_money(c), runway.reporting_currency))
            .unwrap_or_else(|| "—".into());
        let burn = runway
            .monthly_burn
            .map(|m| {
                format!(
                    "{}/mo ({}/Q)",
                    fmt_compact_money(m),
                    fmt_compact_money(m * dec!(3))
                )
            })
            .unwrap_or_else(|| "—".into());
        let months = match runway.status {
            RunwayStatus::CashFlowPositive => "Cash-flow positive".into(),
            RunwayStatus::Burning => runway
                .runway_months
                .map(|m| format!("{:.1} months", m))
                .unwrap_or_else(|| "—".into()),
            RunwayStatus::Unknown => "Unknown".into(),
        };
        let _ = writeln!(out, "- **Total Cash:** {cash}");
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
        let _ = writeln!(out, "## Drug Pipeline & rNPV-lite");
        let _ = writeln!(
            out,
            "| Program | Stage | Modality | Indication | Partner | Peak Sales ($) | PoS % |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- | ---: | ---: |");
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
            let _ = writeln!(
                out,
                "| {}{} | {} | {} | {} | {} | {} | {} |",
                p.name,
                lead,
                p.stage,
                p.modality,
                if p.indication.is_empty() {
                    "—"
                } else {
                    &p.indication
                },
                p.partner_name.as_deref().unwrap_or("—"),
                ps,
                pos
            );
        }
        if let Some(ref pv) = dossier.pipeline_valuation {
            let _ = writeln!(out);
            if let Some(peak) = pv.total_risk_adjusted_peak_sales_usd {
                let _ = writeln!(
                    out,
                    "- **Total Risk-Adjusted Peak Sales:** {}",
                    fmt_compact_money(peak)
                );
            }
            if let Some(val) = pv.total_pipeline_value_usd {
                let _ = writeln!(
                    out,
                    "- **Estimated Pipeline Value (rNPV-lite):** {}",
                    fmt_compact_money(val)
                );
            }
            if let Some(ratio) = pv.pipeline_to_ev_ratio {
                let _ = writeln!(out, "- **Pipeline Value / EV:** {:.2}x", ratio);
            }
        }
        let _ = writeln!(out);
    }

    // Clinical Trials
    if !dossier.trials.is_empty() {
        let _ = writeln!(out, "## Tracked Clinical Trials");
        let _ = writeln!(
            out,
            "| NCT ID | Phase | Status | Primary Completion | Title |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- |");
        for t in &dossier.trials {
            let pc = t
                .primary_completion_date
                .map(|d| d.to_string())
                .unwrap_or_else(|| "—".into());
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                t.nct_id,
                if t.phase.is_empty() { "—" } else { &t.phase },
                t.overall_status,
                pc,
                t.brief_title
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
                c.date_label, c.title, c.catalyst_type, c.impact, c.outcome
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
            "| Fund | Period | Shares | Value ($) | % of Fund | Action |"
        );
        let _ = writeln!(out, "| :--- | :--- | ---: | ---: | ---: | :--- |");
        for h in &fo.rows {
            let fund_label = if h.fund_short_name.trim().is_empty() {
                h.fund_name.as_str()
            } else {
                h.fund_short_name.as_str()
            };
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {:.2}% | {} |",
                fund_label,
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
        };

        let md = render_dossier_markdown(&dossier);
        assert!(md.contains("# VKTX — Viking Therapeutics (NASDAQ)"));
        assert!(md.contains("0001607678"));
        assert!(md.contains("$4.70B"));
        assert!(md.contains("Oral + SC GLP-1/GIP dual agonist."));
    }
}
