use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{Duration, NaiveDate, Utc};
use clap::CommandFactory;
use rust_decimal::dec;

use super::{
    Cli, cusip_mapping, eq_holding, exec_res_json, filing_13f, make_catalyst, make_sec_filing,
    make_trial_hit, mock_services, run_cli_json, run_cli_text, seed_us_stock,
};
use crate::app::storage::Store;
use crate::domain::alerts::{
    AlertDeliveryMode, AlertKind, AlertScope, AlertSeverity, NewResearchAlert,
};
use crate::domain::asset::{AssetType, Currency};
use crate::domain::funds::FundCategory;
use crate::domain::research::{
    BiotechFinancials, CatalystImpact, CatalystType, FilingCategory, SecFilingDocument,
};
use crate::engine::filing_extract::build_document_excerpt;
use crate::market_data::{AssetFundamentals, AssetMetadata, MockProvider, QuoteSummary};
use crate::research_data::MockResearchProvider;

fn biotech_provider() -> MockProvider {
    MockProvider::new()
        .with_metadata(AssetMetadata {
            symbol: "VKTX".into(),
            name: "Viking Therapeutics, Inc.".into(),
            exchange: "NASDAQ".into(),
            currency: Currency::Usd,
            asset_type: AssetType::Stock,
        })
        .with_metadata(AssetMetadata {
            symbol: "ALMS".into(),
            name: "Alumis Inc.".into(),
            exchange: "NASDAQ".into(),
            currency: Currency::Usd,
            asset_type: AssetType::Stock,
        })
}

#[tokio::test]
async fn watchlist_cli_add_list_remove_and_named_watchlist() {
    let store = Store::open_in_memory().unwrap();
    let provider = biotech_provider();

    let add_out = run_cli_text(
        &store,
        &provider,
        &["tome", "watchlist", "add", "VKTX", "ALMS", "--json"],
    )
    .await;
    let add_json: serde_json::Value = serde_json::from_str(&add_out).unwrap();
    assert_eq!(add_json["items"].as_array().unwrap().len(), 2);
    assert_eq!(add_json["items"][0]["ticker"], "VKTX");
    assert_eq!(add_json["items"][0]["registered_new"], true);

    let tsv = run_cli_text(
        &store,
        &provider,
        &["tome", "--compact", "watchlist", "list"],
    )
    .await;
    let lines: Vec<&str> = tsv.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(
        lines[0].starts_with("TICKER\tEXCHANGE\t")
            && lines[1].starts_with("VKTX\tNASDAQ\t")
            && lines[2].starts_with("ALMS\tNASDAQ\t")
    );

    let projected = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "--compact",
            "--fields",
            "ticker,held",
            "watchlist",
            "list",
            "--limit",
            "1",
            "--json",
        ],
    )
    .await;
    assert_eq!(
        projected.lines().count(),
        1,
        "compact JSON must be single-line"
    );
    let parsed: serde_json::Value = serde_json::from_str(&projected).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    assert_eq!(
        parsed[0],
        serde_json::json!({"ticker": "VKTX", "held": false})
    );

    let _ = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "watchlist",
            "add",
            "VKTX",
            "--watchlist",
            "Q4 Catalysts",
            "--create",
            "--json",
        ],
    )
    .await;
    let all_lists = run_cli_json(
        &store,
        &["tome", "watchlist", "list", "--all-lists", "--json"],
    )
    .await;
    let lists = all_lists.as_array().unwrap();
    assert_eq!(lists.len(), 2);
    assert!(
        lists
            .iter()
            .any(|w| w["name"] == "Q4 Catalysts" && w["member_count"] == 1)
    );

    let rm_out = run_cli_text(
        &store,
        &provider,
        &["tome", "watchlist", "remove", "ALMS", "--json"],
    )
    .await;
    let rm_json: serde_json::Value = serde_json::from_str(&rm_out).unwrap();
    assert_eq!(rm_json["items"][0]["ticker"], "ALMS");
    assert_eq!(rm_json["items"][0]["removed"], true);

    let after = run_cli_json(&store, &["tome", "watchlist", "list", "--json"]).await;
    assert_eq!(after.as_array().unwrap().len(), 1);
    assert_eq!(after[0]["ticker"], "VKTX");
}

#[tokio::test]
async fn filings_cli_body_only_highlights_and_summary() {
    let store = Store::open_in_memory().unwrap();
    let provider = MockProvider::new();
    let asset = seed_us_stock(&store, "VKTX", "Viking Therapeutics, Inc.");

    let raw_text = "UNITED STATES\nSECURITIES AND EXCHANGE COMMISSION\nWashington, D.C. 20549\nFORM 8-K\nCURRENT REPORT\nCheck the appropriate box below if the Form 8-K filing is intended to simultaneously satisfy the filing obligation:\n[ ] Written communications pursuant to Rule 425 under the Securities Act\nItem 8.01 Other Events.\nViking Therapeutics Announces Positive Phase 2b Topline Results from NCT06068946.\nTreatment met its primary endpoint with 14.7% weight loss (p < 0.0001) vs placebo.\nWe thank all patients and clinical trial investigators for their continued participation.\nCash and marketable securities of $903 million are expected to fund operations into 2028.\nAbout Viking Therapeutics, Inc.\nViking Therapeutics is a clinical-stage biopharmaceutical company focused on metabolic disorders.\nForward-Looking Statements\nThis press release contains forward-looking statements within the meaning of the Private Securities Litigation Reform Act of 1995.\nSIGNATURES\nPursuant to the requirements of the Securities Exchange Act of 1934, the registrant has duly caused this report to be signed.";

    let today = Utc::now().date_naive();
    let acc = "0001564590-26-009999";
    store
        .upsert_sec_filings_batch(&[make_sec_filing(
            asset.id(),
            acc,
            "8-K",
            FilingCategory::Material,
            today,
            vec!["8.01"],
        )])
        .unwrap();
    store
        .upsert_sec_filing_documents_batch(&[SecFilingDocument {
            asset_id: asset.id(),
            accession_number: acc.into(),
            doc_role: "primary".into(),
            doc_type: "8-K".into(),
            filename: "f8k.htm".into(),
            description: Some("Current Report".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/f8k.htm"
                .into(),
            plain_text: raw_text.to_string(),
            char_count: raw_text.chars().count(),
            excerpt: build_document_excerpt(raw_text, 220),
            fetched_at: Utc::now(),
        }])
        .unwrap();

    let body_out = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "research",
            "filings",
            "VKTX",
            "--latest",
            "--body-only",
        ],
    )
    .await;
    assert!(
        body_out.contains("[body-only]")
            && body_out.contains("Item 8.01 Other Events.")
            && body_out.contains("NCT06068946")
    );
    assert!(
        !body_out.contains("SECURITIES AND EXCHANGE COMMISSION")
            && !body_out.contains("Private Securities Litigation Reform Act")
            && !body_out.contains("SIGNATURES")
    );

    let hi_out = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "research",
            "filings",
            "VKTX",
            "--latest",
            "--highlights",
        ],
    )
    .await;
    assert!(
        hi_out.contains("[highlights]")
            && hi_out.contains("p < 0.0001")
            && hi_out.contains("$903 million")
    );
    assert!(
        !hi_out.contains("continued participation")
            && !hi_out.contains("Private Securities Litigation Reform Act")
    );

    let summary_json = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "--compact",
            "research",
            "filings",
            "VKTX",
            "--json",
            "--summary",
        ],
    )
    .await;
    assert_eq!(summary_json.lines().count(), 1);
    let parsed: serde_json::Value = serde_json::from_str(&summary_json).unwrap();
    assert!(parsed[0].get("plain_text").is_none() && parsed[0].get("document").is_none());
    assert_eq!(parsed[0]["accession_number"], acc);
    assert_eq!(parsed[0]["signals"]["nct_ids"][0], "NCT06068946");
}

#[tokio::test]
async fn research_brief_single_call_offline_compact_fields_and_summary() {
    let store = Store::open_in_memory().unwrap();
    let provider = MockProvider::new();
    let asset = seed_us_stock(&store, "VKTX", "Viking Therapeutics, Inc.");
    let wl = store.get_or_create_default_watchlist().unwrap();
    store.add_watchlist_member(wl.id, asset.id()).unwrap();

    let now = Utc::now();
    let mut quote = QuoteSummary::from_price("VKTX", dec!(42.50), now);
    quote.day_change_pct = Some(dec!(3.25));
    quote.fifty_two_week_low = Some(dec!(24.00));
    quote.fifty_two_week_high = Some(dec!(81.00));
    store
        .upsert_cached_quote(asset.market_symbol(), &quote)
        .unwrap();

    let mut fundamentals = AssetFundamentals::empty("VKTX", now);
    fundamentals.market_cap = Some(4_800_000_000);
    fundamentals.target_mean = Some(dec!(95.00));
    store
        .upsert_cached_fundamentals(asset.market_symbol(), &fundamentals)
        .unwrap();

    let today = now.date_naive();
    let mut fin = BiotechFinancials::empty(asset.id(), "USD");
    fin.cash_and_equivalents = Some(dec!(900_000_000));
    fin.quarterly_operating_burn = Some(dec!(45_000_000));
    fin.period_end_date = Some(today);
    store.upsert_biotech_financials(&fin).unwrap();

    store
        .create_catalyst(&make_catalyst(
            asset.id(),
            "Phase 3 VANQUISH topline readout",
            CatalystType::Phase3Readout,
            today + Duration::days(30),
            CatalystImpact::High,
            now,
        ))
        .unwrap();
    store
        .insert_alerts_deduped(&[NewResearchAlert {
            asset_id: Some(asset.id()),
            fund_id: None,
            scope: AlertScope::Watchlist,
            dedupe_key: "brief-test-alert".into(),
            kind: AlertKind::CatalystUpcoming,
            delivery_mode: AlertDeliveryMode::InstantPush,
            severity: AlertSeverity::Warning,
            title: "VKTX Phase 3 readout in 30d".into(),
            body: "Full alert body details".into(),
            link_target: None,
            triggered_at: now,
        }])
        .unwrap();
    store
        .save_press_releases(
            asset.id(),
            &[crate::domain::alerts::PressRelease {
                asset_id: asset.id(),
                guid: "brief-pr-1".into(),
                source: "GlobeNewswire".into(),
                title: "Viking Announces ASCO GI Oral Presentation for VK2735".into(),
                url: Some("https://www.globenewswire.com/news-release/vktx".into()),
                published_at: now,
                is_material_pr: true,
                fetched_at: now,
            }],
        )
        .unwrap();

    let text = run_cli_text(&store, &provider, &["tome", "research", "brief", "VKTX"]).await;
    for needle in [
        "VKTX — Viking Therapeutics, Inc.",
        "Price 42.50 USD",
        "Phase 3 VANQUISH topline readout",
        "1 unread / 1 recent",
        "PRs      : 1 recent (1 material)",
        "ASCO GI Oral Presentation",
    ] {
        assert!(text.contains(needle));
    }

    let compact_txt = run_cli_text(
        &store,
        &provider,
        &["tome", "--compact", "research", "brief", "VKTX"],
    )
    .await;
    for needle in [
        "VKTX\tNASDAQ\tWATCH\tprice=42.50 USD",
        "CATALYST\t",
        "ALERT\t",
        "PR\t",
        "\tMATERIAL\tGlobeNewswire\t",
    ] {
        assert!(compact_txt.contains(needle));
    }
    assert!(
        !compact_txt.contains("PRs      :"),
        "compact TSV output must not leak human-readable PR header"
    );

    let projected = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "--compact",
            "--fields",
            "ticker,scorecard,top_catalysts,recent_press_releases",
            "research",
            "brief",
            "VKTX",
            "--summary",
            "--json",
        ],
    )
    .await;
    assert_eq!(projected.lines().count(), 1);
    let parsed: serde_json::Value = serde_json::from_str(&projected).unwrap();
    let obj = parsed.as_object().unwrap();
    assert_eq!(obj.len(), 4);
    assert_eq!(obj["ticker"], "VKTX");
    assert!(
        obj["scorecard"].get("rules").is_none(),
        "--summary should omit rules"
    );
    assert_eq!(obj["top_catalysts"].as_array().unwrap().len(), 1);
    assert_eq!(obj["recent_press_releases"].as_array().unwrap().len(), 1);
    assert!(
        obj["recent_press_releases"][0].get("url").is_none(),
        "--summary/--compact should omit PR URL"
    );

    let alerts_json = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "--compact",
            "alerts",
            "list",
            "--unread",
            "--ticker",
            "VKTX",
            "--limit",
            "1",
            "--summary",
            "--json",
        ],
    )
    .await;
    assert_eq!(alerts_json.lines().count(), 1);
    let alerts_val: serde_json::Value = serde_json::from_str(&alerts_json).unwrap();
    assert_eq!(alerts_val.as_array().unwrap().len(), 1);
    assert!(alerts_val[0].get("body").is_none());

    let cats_json = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "--compact",
            "catalysts",
            "--limit",
            "1",
            "--summary",
            "--json",
        ],
    )
    .await;
    assert_eq!(cats_json.lines().count(), 1);
    let cats_val: serde_json::Value = serde_json::from_str(&cats_json).unwrap();
    assert_eq!(cats_val[0]["ticker"], "VKTX");
    assert!(cats_val[0].get("notes").is_none());

    let funds_tsv = run_cli_text(
        &store,
        &provider,
        &["tome", "--compact", "funds", "list", "--limit", "2"],
    )
    .await;
    assert!(funds_tsv.lines().count() <= 3 && funds_tsv.starts_with("SHORT_NAME\tCIK\t"));
}

#[test]
fn tome_research_skill_matches_clap_command_tree() {
    let skill_path = format!(
        "{}/.agents/skills/tome-research/SKILL.md",
        env!("CARGO_MANIFEST_DIR")
    );
    let content = std::fs::read_to_string(&skill_path)
        .unwrap_or_else(|e| panic!("failed to read {skill_path}: {e}"));

    let root = Cli::command();
    let global_longs: HashSet<String> = root
        .get_arguments()
        .filter(|a| a.is_global_set())
        .filter_map(|a| a.get_long().map(|l| format!("--{l}")))
        .collect();

    let mut documented_commands: HashSet<String> = HashSet::new();
    let mut in_command_reference = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## Command Reference") {
            in_command_reference = true;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- Global:") {
            for token in extract_backtick_tokens(rest) {
                assert!(
                    global_longs.contains(&token),
                    "SKILL.md documents unknown global flag '{token}' (known: {global_longs:?})"
                );
            }
            continue;
        }
        if !in_command_reference {
            continue;
        }
        let Some(after_bullet) = trimmed.strip_prefix("- `tome ") else {
            continue;
        };
        let Some((cmd_spec, flags_part)) = after_bullet.split_once('`') else {
            continue;
        };
        let path_tokens: Vec<&str> = cmd_spec
            .split_whitespace()
            .take_while(|tok| !tok.starts_with('<'))
            .collect();
        assert!(
            !path_tokens.is_empty(),
            "empty command path in SKILL.md line: {trimmed}"
        );

        let mut current = &root;
        for &seg in &path_tokens {
            current = current
                .get_subcommands()
                .find(|sc| sc.get_name() == seg)
                .unwrap_or_else(|| {
                    panic!(
                        "SKILL.md references unknown subcommand '{}' in `tome {}`",
                        seg,
                        path_tokens.join(" ")
                    )
                });
        }
        documented_commands.insert(path_tokens.join(" "));

        let valid_longs: HashSet<String> = current
            .get_arguments()
            .filter_map(|a| a.get_long().map(|l| format!("--{l}")))
            .collect();
        for flag in extract_backtick_tokens(flags_part) {
            if flag.starts_with("--") {
                assert!(
                    valid_longs.contains(&flag) || global_longs.contains(&flag),
                    "SKILL.md documents unknown flag '{flag}' for `tome {}` (valid: {valid_longs:?})",
                    path_tokens.join(" ")
                );
            }
        }
    }

    assert!(
        documented_commands.contains("catalysts"),
        "SKILL.md must document `tome catalysts`"
    );
    for group in ["research", "watchlist", "funds", "alerts"] {
        let group_cmd = root
            .get_subcommands()
            .find(|sc| sc.get_name() == group)
            .unwrap_or_else(|| panic!("expected top-level group `{group}`"));
        for sub in group_cmd.get_subcommands().filter(|s| !s.is_hide_set()) {
            let full = format!("{group} {}", sub.get_name());
            assert!(
                documented_commands.contains(&full),
                "SKILL.md is missing command `tome {full}` defined in Cli::command()"
            );
        }
    }
}

fn extract_backtick_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find('`') else { break };
        out.push(rest[..end].trim().to_string());
        rest = &rest[end + 1..];
    }
    out
}

#[tokio::test]
async fn research_brief_sync_auto_registers_and_fetches_market_and_trials() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeCLI test@example.com")
        .unwrap();

    let now = Utc::now();
    let pcd = now.date_naive() + Duration::days(60);
    let mut quote = QuoteSummary::from_price("VKTX", dec!(38.25), now);
    quote.day_change_pct = Some(dec!(1.50));
    quote.fifty_two_week_low = Some(dec!(20.00));
    quote.fifty_two_week_high = Some(dec!(80.00));
    let mut fundamentals = AssetFundamentals::empty("VKTX", now);
    fundamentals.market_cap = Some(4_200_000_000);
    fundamentals.target_mean = Some(dec!(90.00));

    let provider = MockProvider::new()
        .with_metadata(AssetMetadata {
            symbol: "VKTX".into(),
            name: "Viking Therapeutics, Inc.".into(),
            exchange: "NASDAQ".into(),
            currency: Currency::Usd,
            asset_type: AssetType::Stock,
        })
        .with_quote_summary_for_symbol("VKTX", quote)
        .with_fundamentals_for_symbol("VKTX", fundamentals);

    let mock_research = Arc::new(MockResearchProvider::new().with_trial_search(
        "Viking Therapeutics",
        vec![make_trial_hit(
            "NCT06068946",
            "Viking Therapeutics, Inc.",
            "PHASE3",
            "RECRUITING",
            Some(pcd),
        )],
    ));
    let services = mock_services(mock_research);

    let parsed = exec_res_json(
        &store,
        &provider,
        &services,
        &[
            "tome",
            "--compact",
            "research",
            "brief",
            "VKTX",
            "--sync",
            "--json",
        ],
    )
    .await;
    assert_eq!(parsed["ticker"], "VKTX");
    assert_eq!(parsed["market"]["price"], "38.25");
    assert_eq!(parsed["sync_summary"]["quote_synced"], true);
    assert_eq!(parsed["sync_summary"]["trials_discovered"], 1);
    assert_eq!(parsed["top_catalysts"][0]["source"], "trial_pcd");
}

#[tokio::test]
async fn recent_ipo_end_to_end_consensus_discovery_scorecard_and_brief() {
    let store = Store::open_in_memory().unwrap();
    let provider = MockProvider::new();
    let now = Utc::now();
    let today = now.date_naive();
    let (ipo_date, q_latest) = (today - Duration::days(45), today - Duration::days(20));
    let q_prior1 = q_latest - Duration::days(92);
    let q_prior2 = q_prior1 - Duration::days(92);

    let asset = seed_us_stock(&store, "ADRX", "AdrenRx Bio, Inc.");
    store
        .upsert_sec_filings_batch(&[
            make_sec_filing(
                asset.id(),
                "0001999999-26-000001",
                "8-A12B",
                FilingCategory::Other,
                ipo_date,
                vec![],
            ),
            make_sec_filing(
                asset.id(),
                "0001999999-26-000002",
                "424B4",
                FilingCategory::Dilution,
                ipo_date + Duration::days(1),
                vec![],
            ),
        ])
        .unwrap();

    let mut fin = BiotechFinancials::empty(asset.id(), "USD");
    fin.cash_and_equivalents = Some(dec!(350_000_000));
    fin.quarterly_operating_burn = Some(dec!(25_000_000));
    fin.shares_outstanding = Some(dec!(40_200_000));
    fin.shares_1y_ago = Some(dec!(200_000));
    fin.period_end_date = Some(q_latest);
    store.upsert_biotech_financials(&fin).unwrap();

    let cusip = "007999104";
    let mapping = cusip_mapping(cusip, "ADRX", "AdrenRx Bio, Inc.", "manual");
    store
        .upsert_cusip_mappings(std::slice::from_ref(&mapping), false)
        .unwrap();
    let cusip_map = HashMap::from([(cusip.to_string(), mapping)]);
    let spec_funds: Vec<_> = store
        .list_tracked_funds()
        .unwrap()
        .into_iter()
        .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
        .take(2)
        .collect();
    assert_eq!(spec_funds.len(), 2);

    let mature = eq_holding(
        "999999101",
        "Mature Bio",
        dec!(1_000_000),
        dec!(100_000_000),
    );
    let ticker_map = HashMap::from([("ADRX".to_string(), asset.id())]);
    for (idx, fund) in spec_funds.iter().enumerate() {
        let fetched = vec![
            filing_13f(
                &format!("0001-{idx}-q0"),
                q_prior2,
                q_prior2 + Duration::days(40),
                vec![mature.clone()],
            ),
            filing_13f(
                &format!("0001-{idx}-q1"),
                q_prior1,
                q_prior1 + Duration::days(40),
                vec![mature.clone()],
            ),
            filing_13f(
                &format!("0001-{idx}-q2"),
                q_latest,
                q_latest + Duration::days(10),
                vec![
                    mature.clone(),
                    eq_holding(cusip, "AdrenRx Bio, Inc.", dec!(250_000), dec!(3_100_000)),
                ],
            ),
        ];
        store
            .save_fund_13f_filings(fund.id, &fetched, &cusip_map, &ticker_map)
            .unwrap();
    }
    store.relink_fund_holding_assets().unwrap();

    let consensus = run_cli_json(&store, &["tome", "funds", "consensus", "--json"]).await;
    let adrx_row = consensus
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["ticker"] == "ADRX")
        .expect("ADRX in consensus");
    assert_eq!(adrx_row["ipo_status"]["is_recent_ipo"], true);
    assert_eq!(adrx_row["ipo_status"]["is_ipo_debut_quarter"], true);
    assert_eq!(adrx_row["ipo_status"]["source"], "sec_ipo_filing");

    let radar = run_cli_json(&store, &["tome", "research", "discover", "--json"]).await;
    let adrx_cand = radar["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["ticker"] == "ADRX")
        .expect("ADRX surfaces via >=2% weight with IPO debut qualification");
    assert_eq!(adrx_cand["ipo_status"]["is_ipo_debut_quarter"], true);
    assert_eq!(adrx_cand["conviction_cluster"]["new_or_big_add_count"], 0);
    assert!(
        adrx_cand["headline"]
            .as_str()
            .unwrap()
            .contains("IPO debut")
    );

    let sc = run_cli_json(&store, &["tome", "research", "scorecard", "ADRX", "--json"]).await;
    assert_eq!(sc["ipo_status"]["is_recent_ipo"], true);
    let flags_for = |idx: usize| {
        sc["rules"][idx]["flags"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
    };
    assert!(
        flags_for(2).contains(&"RECENT_IPO_13F_DEBUT")
            && !flags_for(2).contains(&"SPECIALIST_CLUSTER_ADD")
    );
    assert!(
        flags_for(3).contains(&"IPO_SHARE_CONVERSION")
            && !flags_for(3).contains(&"HIGH_DILUTION_1Y")
    );

    let brief_txt = run_cli_text(&store, &provider, &["tome", "research", "brief", "ADRX"]).await;
    assert!(brief_txt.contains("Recent IPO"));
}

#[tokio::test]
async fn pro_forma_cash_debt_prefunded_warrants_and_10k_business_summary_end_to_end() {
    let store = Store::open_in_memory().unwrap();
    let provider = MockProvider::default();
    let asset = seed_us_stock(&store, "YARW", "Yarrow Therapeutics");

    let now = Utc::now();
    store
        .upsert_cached_quote(
            asset.market_symbol(),
            &QuoteSummary::from_price("YARW", dec!(10.00), now),
        )
        .unwrap();
    let mut fundamentals = AssetFundamentals::empty("YARW", now);
    fundamentals.market_cap = Some(115_000_000);
    fundamentals.target_mean = Some(dec!(22.00));
    store
        .upsert_cached_fundamentals(asset.market_symbol(), &fundamentals)
        .unwrap();

    let mut fin = BiotechFinancials::empty(asset.id(), "USD");
    fin.cash_and_equivalents = Some(dec!(100_000_000));
    fin.total_debt = Some(dec!(10_000_000));
    fin.quarterly_operating_burn = Some(dec!(25_000_000));
    fin.shares_outstanding = Some(dec!(11_500_000));
    fin.period_end_date = Some(NaiveDate::from_ymd_opt(2026, 9, 30).unwrap());
    store.upsert_biotech_financials(&fin).unwrap();

    let filings = vec![
        make_sec_filing(
            asset.id(),
            "0001-26-000010",
            "10-K",
            FilingCategory::Financial,
            NaiveDate::from_ymd_opt(2026, 3, 15).unwrap(),
            vec![],
        ),
        make_sec_filing(
            asset.id(),
            "0001-26-000020",
            "8-K",
            FilingCategory::Material,
            NaiveDate::from_ymd_opt(2026, 11, 10).unwrap(),
            vec!["1.01", "8.01"],
        ),
        make_sec_filing(
            asset.id(),
            "0001-26-000030",
            "8-K",
            FilingCategory::Material,
            NaiveDate::from_ymd_opt(2026, 11, 25).unwrap(),
            vec!["2.03"],
        ),
    ];
    store.upsert_sec_filings_batch(&filings).unwrap();

    let selected = crate::app::server::select_material_uncached_filings(
        &filings,
        &HashSet::new(),
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
    );
    let selected_accs: HashSet<&str> = selected
        .iter()
        .map(|f| f.accession_number.as_str())
        .collect();
    assert!(
        selected_accs.contains("0001-26-000010")
            && selected_accs.contains("0001-26-000020")
            && selected_accs.contains("0001-26-000030")
    );

    let doc = |acc: &str, role: &str, ty: &str, text: &str, excerpt: &str| SecFilingDocument {
        asset_id: asset.id(),
        accession_number: acc.into(),
        doc_role: role.into(),
        doc_type: ty.into(),
        filename: format!("{acc}.htm"),
        description: None,
        sec_url: format!("https://www.sec.gov/{acc}"),
        plain_text: text.into(),
        char_count: text.len(),
        excerpt: excerpt.into(),
        fetched_at: Utc::now(),
    };
    store
        .upsert_sec_filing_documents_batch(&[
            doc("0001-26-000010", "business_summary", "10-K", "=== ITEM 1: BUSINESS & PIPELINE OVERVIEW (10-K) ===\nYarrow Therapeutics develops precision therapies.\n=== COLLABORATION, LICENSE & DEAL ECONOMICS ===\nUnder our license agreement with PharmaCo, we received a $30M upfront payment and tiered double-digit royalties on net sales.\n=== SHARE STRUCTURE & PRE-FUNDED WARRANTS ===\nAs of year end, there were 11.5 million shares of common stock outstanding and pre-funded warrants to purchase up to 23.7 million shares of common stock at $0.0001 per share.", "Yarrow Therapeutics develops precision therapies."),
            doc("0001-26-000020", "ex99_1", "EX-99.1", "Yarrow Therapeutics closed its underwritten public offering for net proceeds of approximately $125.0 million.", "Yarrow closed its underwritten public offering for $125M."),
            doc("0001-26-000030", "primary", "8-K", "The company entered into a Loan and Security Agreement with Hercules Capital for a term loan facility of up to $150 million, with $65.0 million funded at closing.", "Hercules Capital term loan facility with $65M funded at closing."),
        ])
        .unwrap();

    let runway = run_cli_json(&store, &["tome", "research", "runway", "YARW", "--json"]).await;
    assert_eq!(runway["summary"]["cash_is_pro_forma"], true);
    assert_eq!(runway["summary"]["debt_is_pro_forma"], true);
    assert_eq!(runway["summary"]["total_cash"], "290000000");
    assert_eq!(runway["summary"]["total_debt"], "75000000");
    assert_eq!(runway["summary"]["net_cash"], "215000000");
    assert_eq!(runway["summary"]["pre_funded_warrant_shares"], "23700000");
    assert_eq!(runway["summary"]["fully_diluted_shares"], "35200000");
    assert_eq!(
        runway["summary"]["post_quarter_financings"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let brief = run_cli_json(&store, &["tome", "research", "brief", "YARW", "--json"]).await;
    assert_eq!(brief["market"]["market_cap_is_pro_forma"], true);
    assert_eq!(brief["market"]["pro_forma_market_cap"], "352000000.00");
    assert_eq!(brief["market"]["est_ev_usd"], "137000000.00");
    assert_eq!(brief["runway"]["cash_is_pro_forma"], true);
    assert_eq!(brief["runway"]["pre_funded_warrant_shares"], "23700000");

    let brief_txt = run_cli_text(&store, &provider, &["tome", "research", "brief", "YARW"]).await;
    for needle in [
        "Pro-Forma:",
        "Hercules Capital Draw",
        "Warrants :",
        "pre-funded warrants",
    ] {
        assert!(brief_txt.contains(needle));
    }

    let filings_txt = run_cli_text(
        &store,
        &provider,
        &[
            "tome",
            "research",
            "filings",
            "YARW",
            "--accession",
            "0001-26-000010",
            "--signals",
            "--summary",
        ],
    )
    .await;
    for needle in [
        "Signals — Deals",
        "tiered double-digit royalties",
        "Signals — Warrants",
    ] {
        assert!(filings_txt.contains(needle));
    }
}
