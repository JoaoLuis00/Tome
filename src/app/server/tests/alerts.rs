use super::{AppState, router, sample_provider, send_json};
use crate::app::storage::Store;
use crate::domain::asset::{Asset, AssetType, Currency, Ticker};
use crate::domain::transaction::{Transaction, TransactionType};
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::dec;
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

#[tokio::test]
async fn phase_6e_prs_alerts_policies_channels_digest_settings_and_dossier_export() {
    use crate::app::server::ResearchServices;
    use crate::domain::alerts::PressRelease;
    use crate::domain::research::{
        Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision,
    };
    use crate::ids::CatalystId;
    use crate::research_data::{MockResearchProvider, PressReleaseProvider};

    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    // Hold VKTX so it is classified as AlertScope::Held (Priority 1)
    let buy = Transaction::new(
        portfolio.id(),
        aid,
        Utc::now().date_naive(),
        TransactionType::buy(dec!(100), dec!(40)).unwrap(),
        None,
    )
    .unwrap();
    store.upsert_transaction(&buy).unwrap();

    // Add an upcoming catalyst tomorrow (1d -> Held promotes WeeklyDigest to InstantPush)
    let now = Utc::now();
    let tomorrow = now.date_naive() + chrono::Duration::days(1);
    store
        .create_catalyst(&Catalyst {
            id: CatalystId::new(),
            asset_id: aid,
            program_id: None,
            trial_id: None,
            title: "Phase 3 VANQUISH readout".into(),
            catalyst_type: CatalystType::Phase3Readout,
            date_precision: DatePrecision::Exact,
            target_date: tomorrow,
            date_label: tomorrow.to_string(),
            impact: CatalystImpact::Binary,
            outcome: CatalystOutcome::Upcoming,
            outcome_notes: String::new(),
            source: "manual".into(),
            external_id: None,
            notes: String::new(),
            created_at: now,
            updated_at: now,
        })
        .unwrap();

    // Configure mock press releases
    let pr1 = PressRelease {
        asset_id: aid,
        guid: "pr-baseline".into(),
        source: "GlobeNewswire".into(),
        title: "FDA Grants Fast Track Designation".into(),
        url: Some("https://example.com/pr1".into()),
        published_at: now - chrono::Duration::hours(2),
        is_material_pr: true,
        fetched_at: now,
    };
    let mock = Arc::new(MockResearchProvider::new().with_press_releases(aid, vec![pr1.clone()]));
    let services = ResearchServices {
        press_releases: Arc::clone(&mock) as Arc<dyn PressReleaseProvider>,
        ..ResearchServices::default()
    };

    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. Save custom Company IR RSS URL & reject bad URL scheme
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/feed"),
        Some(json!({ "ir_rss_url": "file:///etc/passwd" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, feed_body) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/feed"),
        Some(json!({ "ir_rss_url": "https://ir.vikingtherapeutics.com/rss" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        feed_body["ir_rss_url"],
        "https://ir.vikingtherapeutics.com/rss"
    );

    // 2. First PR sync is a silent baseline (0 alerts created)
    let (status, sync_body) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/press-releases/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sync_body["was_first_sync"], true);
    assert_eq!(sync_body["inserted_count"], 1);
    assert_eq!(sync_body["alerts_created"], 0);

    let (status, prs_body) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/press-releases"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(prs_body["press_releases"].as_array().unwrap().len(), 1);

    // 3. Alert Policies GET & PUT
    let (status, pol_body) = send_json(&app, Method::GET, "/api/alert-policies", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        pol_body["policies"].as_array().unwrap().len(),
        crate::domain::alerts::AlertKind::ALL.len()
    );

    let (status, pol_upd) = send_json(
        &app,
        Method::PUT,
        "/api/alert-policies",
        Some(json!({
            "policies": [
                { "alert_kind": "price_spike", "held_mode": "instant_push", "watchlist_mode": "in_app" }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        pol_upd["policies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["alert_kind"] == "price_spike" && p["watchlist_mode"] == "in_app")
    );

    // 4. Notification Channels CRUD + secret masking + preservation on PATCH
    let (status, ch_body) = send_json(
        &app,
        Method::POST,
        "/api/notification-channels",
        Some(json!({
            "name": "Phone ntfy",
            "kind": "ntfy",
            "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome-test\",\"token\":\"tk_supersecret_9999\"}",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let ch_id = ch_body["id"].as_str().unwrap().to_string();
    assert!(
        ch_body["config_json"]
            .as_str()
            .unwrap()
            .contains("****9999")
    );
    assert!(
        !ch_body["config_json"]
            .as_str()
            .unwrap()
            .contains("supersecret")
    );

    let (status, ch_upd) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/notification-channels/{ch_id}"),
        Some(json!({
            "name": "Phone ntfy renamed",
            "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome-test-2\",\"token\":\"  ****9999  \"}",
            "enabled": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ch_upd["name"], "Phone ntfy renamed");
    assert_eq!(ch_upd["enabled"], false);
    assert!(ch_upd["config_json"].as_str().unwrap().contains("****9999"));
    // Verify the persisted secret in SQLite was preserved verbatim (not overwritten with "****9999")
    let ch_uuid = ch_id.parse().expect("valid channel id");
    let raw_ch = state
        .store_arc()
        .lock()
        .unwrap()
        .get_notification_channel(ch_uuid)
        .unwrap()
        .expect("channel exists in DB");
    assert!(
        raw_ch.config_json.contains("tk_supersecret_9999"),
        "PATCH must preserve raw DB secret, got: {}",
        raw_ch.config_json
    );
    assert!(!raw_ch.config_json.contains("****9999"));

    // 5. Run alert check (emits 1d catalyst alert with InstantPush for Held)
    let (status, check_body) = send_json(
        &app,
        Method::POST,
        "/api/alerts/check",
        Some(json!({ "notify": false, "sync_feeds": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(check_body["new_alerts"].as_u64().unwrap() >= 1);

    // Re-running check is idempotent (0 new deduped alerts)
    let (status, check2) = send_json(
        &app,
        Method::POST,
        "/api/alerts/check",
        Some(json!({ "notify": false, "sync_feeds": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(check2["new_alerts"], 0);

    // List alerts & mark all read
    let (status, alerts_body) = send_json(&app, Method::GET, "/api/alerts", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(alerts_body["unread_count"].as_u64().unwrap() >= 1);
    let alert_id = alerts_body["alerts"][0]["id"].as_str().unwrap();

    let (status, read_one) = send_json(
        &app,
        Method::POST,
        &format!("/api/alerts/{alert_id}/read"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read_one["marked"], 1);

    let (status, read_all) = send_json(&app, Method::POST, "/api/alerts/read-all", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read_all["unread_count"], 0);

    // 6. Weekly Digest preview includes VKTX under Held section
    let (status, digest_body) =
        send_json(&app, Method::GET, "/api/alerts/digest?days=7", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        digest_body["digest"]["held"]["catalysts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        digest_body["markdown"]
            .as_str()
            .unwrap()
            .contains("Portfolio Holdings")
    );
    assert!(digest_body["markdown"].as_str().unwrap().contains("VKTX"));

    // 7. Extended Settings PUT & validation
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "weekly_digest_timezone": "Not/A_Zone" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, settings_body) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "weekly_digest_day": "monday",
            "weekly_digest_time": "08:30",
            "weekly_digest_timezone": "Europe/Lisbon",
            "price_spike_held_pct": "12"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        settings_body["weekly_digest_timezone"]["value"],
        "Europe/Lisbon"
    );
    assert_eq!(settings_body["price_spike_held_pct"]["value"], "12");

    // 8. Dossier Export (Markdown & JSON)
    let md_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/api/assets/{aid}/dossier?format=md"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(md_resp.status(), StatusCode::OK);
    let md_bytes = to_bytes(md_resp.into_body(), usize::MAX).await.unwrap();
    let md_text = String::from_utf8(md_bytes.to_vec()).unwrap();
    assert!(md_text.contains("# VKTX — Viking Therapeutics (NASDAQ)"));
    assert!(md_text.contains("Phase 3 VANQUISH readout"));
    assert!(md_text.contains("FDA Grants Fast Track Designation"));

    let (status, json_dossier) = send_json(
        &app,
        Method::GET,
        &format!("/api/assets/{aid}/dossier?format=json"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json_dossier["asset"]["ticker"], "VKTX");
    assert_eq!(json_dossier["catalysts"].as_array().unwrap().len(), 1);
    assert_eq!(json_dossier["press_releases"].as_array().unwrap().len(), 1);

    // 9. Delete notification channel
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/notification-channels/{ch_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn phase_6e_pr6_review_regressions() {
    use crate::app::server::ResearchServices;
    use crate::domain::research::{AssetExternalId, FilingCategory, PROVIDER_SEC_CIK, SecFiling};
    use crate::research_data::{FilingsProvider, FilingsSyncResult, MockResearchProvider};

    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = Asset::new(
        Ticker::new("VKTX"),
        "Viking Therapeutics",
        "NASDAQ",
        Currency::Usd,
        AssetType::Stock,
    );
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();
    let buy = Transaction::new(
        portfolio.id(),
        aid,
        Utc::now().date_naive(),
        TransactionType::buy(dec!(10), dec!(40)).unwrap(),
        None,
    )
    .unwrap();
    store.upsert_transaction(&buy).unwrap();

    // Pre-seed CIK row WITHOUT `filings_synced_at` (simulates PUT /cik or sync_runway before first filings sync)
    let now = Utc::now();
    store
        .upsert_asset_external_id(&AssetExternalId {
            asset_id: aid,
            provider: PROVIDER_SEC_CIK.to_string(),
            external_id: "0001607678".to_string(),
            metadata_json: Some(json!({ "entity_name": "Viking Therapeutics" }).to_string()),
            synced_at: now,
        })
        .unwrap();

    let filing = SecFiling {
        asset_id: aid,
        accession_number: "0001607678-26-000010".into(),
        form_type: "8-K".into(),
        category: FilingCategory::Material,
        filing_date: now.date_naive(),
        report_date: Some(now.date_naive()),
        primary_document: Some("vktx-8k.htm".into()),
        description: Some("Item 8.01 Other Events".into()),
        sec_url: "https://www.sec.gov/Archives/edgar/data/1607678/000160767826000010/vktx-8k.htm"
            .into(),
        source: "sec_edgar".into(),
        items: vec!["8.01".into()],
    };
    let mock = Arc::new(MockResearchProvider::new().with_filings(
        aid,
        FilingsSyncResult {
            cik: "0001607678".into(),
            entity_name: Some("Viking Therapeutics".into()),
            filings: vec![filing],
        },
    ));
    let services = ResearchServices {
        filings: Arc::clone(&mock) as Arc<dyn FilingsProvider>,
        ..ResearchServices::default()
    };
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(services);
    let app = router(state.clone());

    // 1. AlertPolicy serde wire names accept sec_material_8k and fund_13f_update
    let (status, pol_upd) = send_json(
        &app,
        Method::PUT,
        "/api/alert-policies",
        Some(json!({
            "policies": [
                { "alert_kind": "sec_material_8k", "held_mode": "instant_push", "watchlist_mode": "in_app" },
                { "alert_kind": "fund_13f_update", "held_mode": "weekly_digest", "watchlist_mode": "off" }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let policies = pol_upd["policies"].as_array().unwrap();
    assert!(
        policies
            .iter()
            .any(|p| p["alert_kind"] == "sec_material_8k" && p["watchlist_mode"] == "in_app")
    );
    assert!(
        policies
            .iter()
            .any(|p| p["alert_kind"] == "fund_13f_update" && p["watchlist_mode"] == "off")
    );

    // 2. POST /api/notification-channels rejects masked secret placeholders
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/notification-channels",
        Some(json!({
            "name": "Bad masked",
            "kind": "ntfy",
            "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome\",\"token\":\"****9999\"}",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 3. PUT /api/settings validates atomically (invalid later field does not persist earlier field),
    //    rejects comma-only pr_keywords, and canonicalizes day/time
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "price_spike_held_pct": "25",
            "weekly_digest_timezone": "Invalid/Zone"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, after_fail) = send_json(&app, Method::GET, "/api/settings", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(
        after_fail["price_spike_held_pct"]["value"], "25",
        "failed PUT /api/settings must not partially persist earlier valid fields"
    );

    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({ "pr_keywords": " , , , " })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, canon) = send_json(
        &app,
        Method::PUT,
        "/api/settings",
        Some(json!({
            "weekly_digest_day": "MONDAY",
            "weekly_digest_time": "8:5"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(canon["weekly_digest_day"]["value"], "monday");
    assert_eq!(canon["weekly_digest_time"]["value"], "08:05");

    // 4. Digest days query rejects out-of-range values instead of silently clamping
    let (status, _) = send_json(&app, Method::GET, "/api/alerts/digest?days=0", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send_json(&app, Method::GET, "/api/alerts/digest?days=91", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 5. Feed URL validation blocks private/loopback hosts and allows hex-letter public domains
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/feed"),
        Some(json!({ "ir_rss_url": "http://127.0.0.1:8080/rss" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/assets/{aid}/feed"),
        Some(json!({ "ir_rss_url": "https://cafe.de/rss" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 6. First filings sync is silent even when CIK row pre-existed, and alert check does not re-emit baseline
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/assets/{aid}/filings/sync"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, check_body) = send_json(
        &app,
        Method::POST,
        "/api/alerts/check",
        Some(json!({ "notify": false, "sync_feeds": false })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        check_body["new_alerts"], 0,
        "first SEC filings sync baseline must not emit alerts on subsequent alert check"
    );
}
