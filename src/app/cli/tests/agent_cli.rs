use std::collections::HashSet;
use std::sync::Arc;

use chrono::{Duration, NaiveDate, Utc};
use clap::{CommandFactory, Parser};
use rust_decimal::dec;

use crate::app::server::ResearchServices;
use crate::app::storage::Store;
use crate::domain::alerts::{
    AlertDeliveryMode, AlertKind, AlertScope, AlertSeverity, NewResearchAlert,
};
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::research::{
    BiotechFinancials, Catalyst, CatalystImpact, CatalystOutcome, CatalystType,
    ClinicalTrialSearchHit, DatePrecision, FilingCategory, SecFiling, SecFilingDocument,
};
use crate::engine::filing_extract::build_document_excerpt;
use crate::ids::CatalystId;
use crate::market_data::{AssetFundamentals, AssetMetadata, MockProvider, QuoteSummary};
use crate::research_data::{
    ClinicalTrialsProvider, FilingsProvider, InstitutionalHoldingsProvider, MockResearchProvider,
    NoopAnalystRatingsProvider, XbrlFinancialsProvider,
};

use super::super::{Cli, execute_with_research};
use super::run_cli_json;

async fn run_cli_text(store: &Store, provider: &MockProvider, argv: &[&str]) -> String {
    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from(argv).expect("CLI args should parse"),
        store,
        provider,
        &ResearchServices::default(),
        &mut buf,
    )
    .await
    .expect("CLI command should succeed");
    String::from_utf8(buf).unwrap()
}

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

    // Batch add auto-registers unknown symbols and adds them to default watchlist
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

    // Compact TSV list
    let tsv = run_cli_text(
        &store,
        &provider,
        &["tome", "--compact", "watchlist", "list"],
    )
    .await;
    let lines: Vec<&str> = tsv.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].starts_with("TICKER\tEXCHANGE\t"));
    assert!(lines[1].starts_with("VKTX\tNASDAQ\t"));
    assert!(lines[2].starts_with("ALMS\tNASDAQ\t"));

    // Compact + --fields JSON projection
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

    // Named watchlist with --create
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

    // Remove ALMS from default watchlist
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
    let asset = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics, Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset).unwrap();

    let raw_text = "\
UNITED STATES
SECURITIES AND EXCHANGE COMMISSION
Washington, D.C. 20549
FORM 8-K
CURRENT REPORT
Check the appropriate box below if the Form 8-K filing is intended to simultaneously satisfy the filing obligation:
[ ] Written communications pursuant to Rule 425 under the Securities Act
Item 8.01 Other Events.
Viking Therapeutics Announces Positive Phase 2b Topline Results from NCT06068946.
Treatment met its primary endpoint with 14.7% weight loss (p < 0.0001) vs placebo.
We thank all patients and clinical trial investigators for their continued participation.
Cash and marketable securities of $903 million are expected to fund operations into 2028.
About Viking Therapeutics, Inc.
Viking Therapeutics is a clinical-stage biopharmaceutical company focused on metabolic disorders.
Forward-Looking Statements
This press release contains forward-looking statements within the meaning of the Private Securities Litigation Reform Act of 1995.
SIGNATURES
Pursuant to the requirements of the Securities Exchange Act of 1934, the registrant has duly caused this report to be signed.";

    let today = Utc::now().date_naive();
    store
        .upsert_sec_filings_batch(&[SecFiling {
            asset_id: asset.id(),
            accession_number: "0001564590-26-009999".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: today,
            report_date: Some(today),
            primary_document: Some("f8k.htm".into()),
            description: Some("Current Report".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000156459026009999/f8k.htm"
                .into(),
            source: "mock_sec".into(),
            items: vec!["8.01".into()],
        }])
        .unwrap();

    let doc = SecFilingDocument {
        asset_id: asset.id(),
        accession_number: "0001564590-26-009999".into(),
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
    };
    store.upsert_sec_filing_documents_batch(&[doc]).unwrap();

    // --body-only strips SEC cover page, About, Forward-Looking, and SIGNATURES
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
    assert!(body_out.contains("[body-only]"));
    assert!(body_out.contains("Item 8.01 Other Events."));
    assert!(body_out.contains("NCT06068946"));
    assert!(!body_out.contains("SECURITIES AND EXCHANGE COMMISSION"));
    assert!(!body_out.contains("Private Securities Litigation Reform Act"));
    assert!(!body_out.contains("SIGNATURES"));

    // --highlights drops fluff filler and retains clinical + cash signals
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
    assert!(hi_out.contains("[highlights]"));
    assert!(hi_out.contains("p < 0.0001"));
    assert!(hi_out.contains("$903 million"));
    assert!(!hi_out.contains("continued participation"));
    assert!(!hi_out.contains("Private Securities Litigation Reform Act"));

    // --summary --json --compact omits full plain_text and emits single-line JSON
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
    assert!(parsed[0].get("plain_text").is_none());
    assert!(parsed[0].get("document").is_none());
    assert_eq!(parsed[0]["accession_number"], "0001564590-26-009999");
    assert_eq!(parsed[0]["signals"]["nct_ids"][0], "NCT06068946");
}

#[tokio::test]
async fn research_brief_single_call_offline_compact_fields_and_summary() {
    let store = Store::open_in_memory().unwrap();
    let provider = MockProvider::new();
    let asset = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics, Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset).unwrap();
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

    let cat_date = today + Duration::days(30);
    store
        .create_catalyst(&Catalyst {
            id: CatalystId::new(),
            asset_id: asset.id(),
            program_id: None,
            trial_id: None,
            title: "Phase 3 VANQUISH topline readout".into(),
            catalyst_type: CatalystType::Phase3Readout,
            target_date: cat_date,
            date_precision: DatePrecision::Exact,
            date_label: cat_date.to_string(),
            impact: CatalystImpact::High,
            outcome: CatalystOutcome::Upcoming,
            notes: "Primary weight-loss endpoint".into(),
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            created_at: now,
            updated_at: now,
        })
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

    // Human-readable brief
    let text = run_cli_text(&store, &provider, &["tome", "research", "brief", "VKTX"]).await;
    assert!(text.contains("VKTX — Viking Therapeutics, Inc."));
    assert!(text.contains("Price 42.50 USD"));
    assert!(text.contains("Phase 3 VANQUISH topline readout"));
    assert!(text.contains("1 unread / 1 recent"));
    assert!(text.contains("PRs      : 1 recent (1 material)"));
    assert!(text.contains("ASCO GI Oral Presentation"));

    // Compact text brief
    let compact_txt = run_cli_text(
        &store,
        &provider,
        &["tome", "--compact", "research", "brief", "VKTX"],
    )
    .await;
    assert!(compact_txt.contains("VKTX\tNASDAQ\tWATCH\tprice=42.50 USD"));
    assert!(compact_txt.contains("CATALYST\t"));
    assert!(compact_txt.contains("ALERT\t"));
    assert!(compact_txt.contains("PR\t"));
    assert!(compact_txt.contains("\tMATERIAL\tGlobeNewswire\t"));
    assert!(
        !compact_txt.contains("PRs      :"),
        "compact TSV output must not leak human-readable PR header"
    );

    // Global --compact + --fields JSON projection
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

    // Alerts list + Catalysts + Funds list compact/limit/summary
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
    // Header + at most 2 rows
    assert!(funds_tsv.lines().count() <= 3);
    assert!(funds_tsv.starts_with("SHORT_NAME\tCIK\t"));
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

        // Walk subcommand path tokens (stop at positional placeholders like `<TICKER>`).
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

    // Reverse check: every non-hidden subcommand under research/watchlist/funds/alerts + catalysts
    // must be documented in SKILL.md so new commands don't drift undocumented.
    assert!(
        documented_commands.contains("catalysts"),
        "SKILL.md must document `tome catalysts`"
    );
    for group in ["research", "watchlist", "funds", "alerts"] {
        let group_cmd = root
            .get_subcommands()
            .find(|sc| sc.get_name() == group)
            .unwrap_or_else(|| panic!("expected top-level group `{group}`"));
        for sub in group_cmd.get_subcommands() {
            if sub.is_hide_set() {
                continue;
            }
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
        let Some(end) = rest.find('`') else {
            break;
        };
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
        vec![ClinicalTrialSearchHit {
            nct_id: "NCT06068946".into(),
            brief_title: "Phase 3 VANQUISH Obesity Trial".into(),
            sponsor: "Viking Therapeutics, Inc.".into(),
            phase: "PHASE3".into(),
            overall_status: "RECRUITING".into(),
            conditions: vec!["Obesity".into()],
            interventions: vec!["VK2735".into()],
            enrollment: Some(400),
            primary_completion_date: Some(pcd),
            primary_completion_precision: Some(DatePrecision::Month),
            completion_date: None,
            protocol: None,
        }],
    ));
    let services = ResearchServices {
        filings: mock_research.clone() as Arc<dyn FilingsProvider>,
        xbrl: mock_research.clone() as Arc<dyn XbrlFinancialsProvider>,
        clinical_trials: mock_research.clone() as Arc<dyn ClinicalTrialsProvider>,
        press_releases: mock_research.clone(),
        institutional_holdings: mock_research as Arc<dyn InstitutionalHoldingsProvider>,
        analyst_ratings: Arc::new(NoopAnalystRatingsProvider),
        ..ResearchServices::default()
    };

    let mut buf = Vec::new();
    execute_with_research(
        Cli::try_parse_from([
            "tome",
            "--compact",
            "research",
            "brief",
            "VKTX",
            "--sync",
            "--json",
        ])
        .unwrap(),
        &store,
        &provider,
        &services,
        &mut buf,
    )
    .await
    .unwrap();

    let text = String::from_utf8(buf).unwrap();
    assert_eq!(text.lines().count(), 1);
    let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed["ticker"], "VKTX");
    assert_eq!(parsed["market"]["price"], "38.25");
    assert_eq!(parsed["sync_summary"]["quote_synced"], true);
    assert_eq!(parsed["sync_summary"]["trials_discovered"], 1);
    assert_eq!(parsed["top_catalysts"][0]["source"], "trial_pcd");
}

#[tokio::test]
async fn recent_ipo_end_to_end_consensus_discovery_scorecard_and_brief() {
    use crate::domain::funds::{CusipTickerMapping, FundCategory, PutCall};
    use crate::research_data::{Fetched13fFiling, Fetched13fHolding};

    let store = Store::open_in_memory().unwrap();
    let provider = MockProvider::new();
    let now = Utc::now();
    let today = now.date_naive();
    let ipo_date = today - Duration::days(45);
    let q_latest = today - Duration::days(20);
    let q_prior1 = q_latest - Duration::days(92);
    let q_prior2 = q_prior1 - Duration::days(92);

    let asset = Asset::new(
        Ticker::new("ADRX"),
        "AdrenRx Bio, Inc.",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset).unwrap();

    // SEC IPO filings (8-A12B + 424B4 within 365d, no older 10-K/10-Q)
    store
        .upsert_sec_filings_batch(&[
            SecFiling {
                asset_id: asset.id(),
                accession_number: "0001999999-26-000001".into(),
                form_type: "8-A12B".into(),
                category: FilingCategory::Other,
                filing_date: ipo_date,
                report_date: None,
                primary_document: Some("f8a.htm".into()),
                description: Some("Exchange Registration".into()),
                sec_url: "https://sec.test/f8a.htm".into(),
                source: "sec_edgar".into(),
                items: Vec::new(),
            },
            SecFiling {
                asset_id: asset.id(),
                accession_number: "0001999999-26-000002".into(),
                form_type: "424B4".into(),
                category: FilingCategory::Dilution,
                filing_date: ipo_date + Duration::days(1),
                report_date: None,
                primary_document: Some("f424b4.htm".into()),
                description: Some("Final IPO Prospectus".into()),
                sec_url: "https://sec.test/f424b4.htm".into(),
                source: "sec_edgar".into(),
                items: Vec::new(),
            },
        ])
        .unwrap();

    // XBRL financials showing massive pre-IPO preferred-to-common share jump (+20,000%)
    let mut fin = BiotechFinancials::empty(asset.id(), "USD");
    fin.cash_and_equivalents = Some(dec!(350_000_000));
    fin.quarterly_operating_burn = Some(dec!(25_000_000));
    fin.shares_outstanding = Some(dec!(40_200_000));
    fin.shares_1y_ago = Some(dec!(200_000));
    fin.period_end_date = Some(q_latest);
    store.upsert_biotech_financials(&fin).unwrap();

    // Map CUSIP -> ADRX and seed 2 specialist funds appearing as NEW in debut quarter
    let cusip = "007999104";
    let mut cusip_map = std::collections::HashMap::new();
    let mapping = CusipTickerMapping {
        cusip: cusip.into(),
        ticker: Some("ADRX".into()),
        exchange: Some("NASDAQ".into()),
        figi: None,
        name: Some("AdrenRx Bio, Inc.".into()),
        source: "manual".into(),
        updated_at: now,
    };
    store
        .upsert_cusip_mappings(std::slice::from_ref(&mapping), false)
        .unwrap();
    cusip_map.insert(cusip.to_string(), mapping);

    let spec_funds: Vec<_> = store
        .list_tracked_funds()
        .unwrap()
        .into_iter()
        .filter(|f| f.enabled && f.category == FundCategory::BiotechSpecialist)
        .take(2)
        .collect();
    assert_eq!(spec_funds.len(), 2);

    for (idx, fund) in spec_funds.iter().enumerate() {
        let fetched = vec![
            // 2 prior quarters holding an unrelated mature security
            Fetched13fFiling {
                accession_number: format!("0001-{idx}-q0"),
                period_of_report: q_prior2,
                filing_date: q_prior2 + Duration::days(40),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![Fetched13fHolding {
                    cusip: "999999101".into(),
                    issuer_name: "Mature Bio".into(),
                    title_of_class: "COM".into(),
                    put_call: PutCall::Equity,
                    shares: dec!(1_000_000),
                    value_usd: dec!(100_000_000),
                }],
            },
            Fetched13fFiling {
                accession_number: format!("0001-{idx}-q1"),
                period_of_report: q_prior1,
                filing_date: q_prior1 + Duration::days(40),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![Fetched13fHolding {
                    cusip: "999999101".into(),
                    issuer_name: "Mature Bio".into(),
                    title_of_class: "COM".into(),
                    put_call: PutCall::Equity,
                    shares: dec!(1_000_000),
                    value_usd: dec!(100_000_000),
                }],
            },
            // Latest debut quarter: ADRX appears as NEW at 3% weight (~$3.1M of $103.1M)
            Fetched13fFiling {
                accession_number: format!("0001-{idx}-q2"),
                period_of_report: q_latest,
                filing_date: q_latest + Duration::days(10),
                is_amendment: false,
                amendment_type: None,
                holdings: vec![
                    Fetched13fHolding {
                        cusip: "999999101".into(),
                        issuer_name: "Mature Bio".into(),
                        title_of_class: "COM".into(),
                        put_call: PutCall::Equity,
                        shares: dec!(1_000_000),
                        value_usd: dec!(100_000_000),
                    },
                    Fetched13fHolding {
                        cusip: cusip.into(),
                        issuer_name: "AdrenRx Bio, Inc.".into(),
                        title_of_class: "COM".into(),
                        put_call: PutCall::Equity,
                        shares: dec!(250_000),
                        value_usd: dec!(3_100_000),
                    },
                ],
            },
        ];
        let mut ticker_map = std::collections::HashMap::new();
        ticker_map.insert("ADRX".to_string(), asset.id());
        store
            .save_fund_13f_filings(fund.id, &fetched, &cusip_map, &ticker_map)
            .unwrap();
    }
    store.relink_fund_holding_assets().unwrap();

    // 1. 13F Consensus tags ADRX as confirmed Recent IPO + debut quarter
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

    // 2. Discovery Radar qualifies debut NEW rows (new_or_big_add_count == 0, IPO debut headline)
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

    // 3. Scorecard qualifies Rule 3 (RECENT_IPO_13F_DEBUT, no SPECIALIST_CLUSTER_ADD)
    //    and Rule 4 (IPO_SHARE_CONVERSION, no HIGH_DILUTION_1Y)
    let sc = run_cli_json(&store, &["tome", "research", "scorecard", "ADRX", "--json"]).await;
    assert_eq!(sc["ipo_status"]["is_recent_ipo"], true);
    let r3_flags: Vec<&str> = sc["rules"][2]["flags"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(r3_flags.contains(&"RECENT_IPO_13F_DEBUT"));
    assert!(!r3_flags.contains(&"SPECIALIST_CLUSTER_ADD"));
    let r4_flags: Vec<&str> = sc["rules"][3]["flags"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(r4_flags.contains(&"IPO_SHARE_CONVERSION"));
    assert!(!r4_flags.contains(&"HIGH_DILUTION_1Y"));

    // 4. Research Brief surfaces ipo_status in text & JSON
    let brief_txt = run_cli_text(&store, &provider, &["tome", "research", "brief", "ADRX"]).await;
    assert!(brief_txt.contains("Recent IPO"));
}

#[tokio::test]
async fn pro_forma_cash_debt_prefunded_warrants_and_10k_business_summary_end_to_end() {
    let store = Store::open_in_memory().unwrap();
    let provider = MockProvider::default();

    let asset = Asset::new(
        Ticker::new("YARW"),
        "Yarrow Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&asset).unwrap();

    // Basic market data: $10/sh * 11.5M basic common shares = $115M reported Yahoo Market Cap
    let now = Utc::now();
    let quote = QuoteSummary::from_price("YARW", dec!(10.00), now);
    store
        .upsert_cached_quote(asset.market_symbol(), &quote)
        .unwrap();
    let mut fundamentals = AssetFundamentals::empty("YARW", now);
    fundamentals.market_cap = Some(115_000_000);
    fundamentals.target_mean = Some(dec!(22.00));
    store
        .upsert_cached_fundamentals(asset.market_symbol(), &fundamentals)
        .unwrap();

    // Quarter-end XBRL financials: $100M cash, $10M debt, $25M/Q burn, 11.5M common shares as of 2026-09-30
    let mut fin = BiotechFinancials::empty(asset.id(), "USD");
    fin.cash_and_equivalents = Some(dec!(100_000_000));
    fin.total_debt = Some(dec!(10_000_000));
    fin.quarterly_operating_burn = Some(dec!(25_000_000));
    fin.shares_outstanding = Some(dec!(11_500_000));
    fin.period_end_date = Some(NaiveDate::from_ymd_opt(2026, 9, 30).unwrap());
    store.upsert_biotech_financials(&fin).unwrap();

    // Seed SEC filings:
    //  (a) 10-K with Business & Collaboration/License Agreements + 23.7M Pre-Funded Warrants
    //  (b) Post-quarter 8-K (Item 1.01) for $125M public offering
    //  (c) Post-quarter 8-K (Item 2.03) for $65M Hercules Capital debt draw
    let filings = vec![
        SecFiling {
            asset_id: asset.id(),
            accession_number: "0001-26-000010".into(),
            form_type: "10-K".into(),
            category: FilingCategory::Financial,
            filing_date: NaiveDate::from_ymd_opt(2026, 3, 15).unwrap(),
            report_date: Some(NaiveDate::from_ymd_opt(2025, 12, 31).unwrap()),
            primary_document: Some("yarw-10k.htm".into()),
            description: Some("Annual Report".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1/10/yarw-10k.htm".into(),
            source: "sec_edgar".into(),
            items: vec![],
        },
        SecFiling {
            asset_id: asset.id(),
            accession_number: "0001-26-000020".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: NaiveDate::from_ymd_opt(2026, 11, 10).unwrap(),
            report_date: None,
            primary_document: Some("yarw-8k-offering.htm".into()),
            description: Some("Public Offering".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1/20/yarw-8k.htm".into(),
            source: "sec_edgar".into(),
            items: vec!["1.01".into(), "8.01".into()],
        },
        SecFiling {
            asset_id: asset.id(),
            accession_number: "0001-26-000030".into(),
            form_type: "8-K".into(),
            category: FilingCategory::Material,
            filing_date: NaiveDate::from_ymd_opt(2026, 11, 25).unwrap(),
            report_date: None,
            primary_document: Some("yarw-8k-debt.htm".into()),
            description: Some("Hercules Credit Facility".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1/30/yarw-8k-debt.htm".into(),
            source: "sec_edgar".into(),
            items: vec!["2.03".into()],
        },
    ];
    store.upsert_sec_filings_batch(&filings).unwrap();

    // Verify select_material_uncached_filings picks BOTH post-quarter 8-Ks (incl. Item 2.03) AND the latest 10-K.
    let selected = crate::app::server::select_material_uncached_filings(
        &filings,
        &HashSet::new(),
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
    );
    let selected_accs: std::collections::HashSet<&str> = selected
        .iter()
        .map(|f| f.accession_number.as_str())
        .collect();
    assert!(selected_accs.contains("0001-26-000010"));
    assert!(selected_accs.contains("0001-26-000020"));
    assert!(selected_accs.contains("0001-26-000030"));

    // Cache the extracted documents in SQLite.
    let docs = vec![
        SecFilingDocument {
            asset_id: asset.id(),
            accession_number: "0001-26-000010".into(),
            doc_role: "business_summary".into(),
            doc_type: "10-K".into(),
            filename: "yarw-10k.htm".into(),
            description: Some("10-K Business & Deals Summary".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1/10/yarw-10k.htm".into(),
            plain_text: "=== ITEM 1: BUSINESS & PIPELINE OVERVIEW (10-K) ===\nYarrow Therapeutics develops precision therapies.\n=== COLLABORATION, LICENSE & DEAL ECONOMICS ===\nUnder our license agreement with PharmaCo, we received a $30M upfront payment and tiered double-digit royalties on net sales.\n=== SHARE STRUCTURE & PRE-FUNDED WARRANTS ===\nAs of year end, there were 11.5 million shares of common stock outstanding and pre-funded warrants to purchase up to 23.7 million shares of common stock at $0.0001 per share.".into(),
            char_count: 420,
            excerpt: "Yarrow Therapeutics develops precision therapies.".into(),
            fetched_at: Utc::now(),
        },
        SecFilingDocument {
            asset_id: asset.id(),
            accession_number: "0001-26-000020".into(),
            doc_role: "ex99_1".into(),
            doc_type: "EX-99.1".into(),
            filename: "ex99-1.htm".into(),
            description: Some("Offering Press Release".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1/20/ex99-1.htm".into(),
            plain_text: "Yarrow Therapeutics closed its underwritten public offering for net proceeds of approximately $125.0 million.".into(),
            char_count: 109,
            excerpt: "Yarrow closed its underwritten public offering for $125M.".into(),
            fetched_at: Utc::now(),
        },
        SecFilingDocument {
            asset_id: asset.id(),
            accession_number: "0001-26-000030".into(),
            doc_role: "primary".into(),
            doc_type: "8-K".into(),
            filename: "yarw-8k-debt.htm".into(),
            description: Some("Hercules Term Loan".into()),
            sec_url: "https://www.sec.gov/Archives/edgar/data/1/30/yarw-8k-debt.htm".into(),
            plain_text: "The company entered into a Loan and Security Agreement with Hercules Capital for a term loan facility of up to $150 million, with $65.0 million funded at closing.".into(),
            char_count: 162,
            excerpt: "Hercules Capital term loan facility with $65M funded at closing.".into(),
            fetched_at: Utc::now(),
        },
    ];
    store.upsert_sec_filing_documents_batch(&docs).unwrap();

    // 1. Runway JSON reflects Pro-Forma Cash ($100M + $125M + $65M = $290M), Pro-Forma Debt ($10M + $65M = $75M),
    //    Net Cash ($215M), Pre-Funded Warrants (23.7M), and Fully Diluted Shares (35.2M).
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

    // 2. Research Brief JSON reflects Pro-Forma Market Cap ($10 * 35.2M = $352M) and Pro-Forma EV ($352M - $290M + $75M = $137M)!
    let brief = run_cli_json(&store, &["tome", "research", "brief", "YARW", "--json"]).await;
    assert_eq!(brief["market"]["market_cap_is_pro_forma"], true);
    assert_eq!(brief["market"]["pro_forma_market_cap"], "352000000.00");
    assert_eq!(brief["market"]["est_ev_usd"], "137000000.00");
    assert_eq!(brief["runway"]["cash_is_pro_forma"], true);
    assert_eq!(brief["runway"]["pre_funded_warrant_shares"], "23700000");

    // 3. Research Brief human text surfaces Pro-Forma events and Pre-Funded Warrants cleanly.
    let brief_txt = run_cli_text(&store, &provider, &["tome", "research", "brief", "YARW"]).await;
    assert!(brief_txt.contains("Pro-Forma:"));
    assert!(brief_txt.contains("Hercules Capital Draw"));
    assert!(brief_txt.contains("Warrants :"));
    assert!(brief_txt.contains("pre-funded warrants"));

    // 4. `tome research filings YARW --accession 0001-26-000010 --signals` surfaces deal economics & PFWs.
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
    assert!(filings_txt.contains("Signals — Deals"));
    assert!(filings_txt.contains("tiered double-digit royalties"));
    assert!(filings_txt.contains("Signals — Warrants"));
}
