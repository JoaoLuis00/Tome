use super::{
    AppState, ResearchServices, delete_json, get_json, patch_json, post_empty, post_json, put_json,
    router, sample_provider, stock,
};
use crate::app::storage::Store;
use crate::domain::alerts::PressRelease;
use crate::domain::research::{
    AssetExternalId, Catalyst, CatalystImpact, CatalystOutcome, CatalystType, DatePrecision,
    FilingCategory, PROVIDER_SEC_CIK, SecFiling,
};
use crate::domain::transaction::{Transaction, TransactionType};
use crate::ids::CatalystId;
use crate::research_data::{
    FilingsProvider, FilingsSyncResult, MockResearchProvider, PressReleaseProvider,
};
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use chrono::{Duration, Utc};
use rust_decimal::dec;
use serde_json::json;
use std::sync::Arc;
use tower::ServiceExt;

#[tokio::test]
async fn phase_6e_prs_alerts_policies_channels_digest_settings_and_dossier_export() {
    let store = Store::open_in_memory().unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();

    store
        .upsert_transaction(
            &Transaction::new(
                portfolio.id(),
                aid,
                Utc::now().date_naive(),
                TransactionType::buy(dec!(100), dec!(40)).unwrap(),
                None,
            )
            .unwrap(),
        )
        .unwrap();
    let now = Utc::now();
    let tomorrow = now.date_naive() + Duration::days(1);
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

    let pr1 = PressRelease {
        asset_id: aid,
        guid: "pr-baseline".into(),
        source: "GlobeNewswire".into(),
        title: "FDA Grants Fast Track Designation".into(),
        url: Some("https://example.com/pr1".into()),
        published_at: now - Duration::hours(2),
        is_material_pr: true,
        fetched_at: now,
    };
    let mock = Arc::new(MockResearchProvider::new().with_press_releases(aid, vec![pr1]));
    let state = AppState::new(store, sample_provider(), Duration::minutes(15))
        .with_research_services(ResearchServices {
            press_releases: mock as Arc<dyn PressReleaseProvider>,
            ..ResearchServices::default()
        });
    let app = router(state.clone());

    assert_eq!(
        put_json(
            &app,
            &format!("/api/assets/{aid}/feed"),
            json!({ "ir_rss_url": "file:///etc/passwd" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (st, feed) = put_json(
        &app,
        &format!("/api/assets/{aid}/feed"),
        json!({ "ir_rss_url": "https://ir.vikingtherapeutics.com/rss" }),
    )
    .await;
    assert_eq!(
        (st, feed["ir_rss_url"].as_str()),
        (
            StatusCode::OK,
            Some("https://ir.vikingtherapeutics.com/rss")
        )
    );

    let (st, sync_b) = post_empty(&app, &format!("/api/assets/{aid}/press-releases/sync")).await;
    assert_eq!(
        (
            st,
            sync_b["was_first_sync"].as_bool(),
            sync_b["inserted_count"].as_u64(),
            sync_b["alerts_created"].as_u64()
        ),
        (StatusCode::OK, Some(true), Some(1), Some(0))
    );
    let (st, prs) = get_json(&app, &format!("/api/assets/{aid}/press-releases")).await;
    assert_eq!(
        (st, prs["press_releases"].as_array().unwrap().len()),
        (StatusCode::OK, 1)
    );

    let (st, pol) = get_json(&app, "/api/alert-policies").await;
    assert_eq!(
        (st, pol["policies"].as_array().unwrap().len()),
        (StatusCode::OK, crate::domain::alerts::AlertKind::ALL.len())
    );
    let (st, pol_u) = put_json(&app, "/api/alert-policies", json!({ "policies": [{ "alert_kind": "price_spike", "held_mode": "instant_push", "watchlist_mode": "in_app" }] })).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        pol_u["policies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["alert_kind"] == "price_spike" && p["watchlist_mode"] == "in_app")
    );

    let (st, ch) = post_json(&app, "/api/notification-channels", json!({ "name": "Phone ntfy", "kind": "ntfy", "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome-test\",\"token\":\"tk_supersecret_9999\"}", "enabled": true })).await;
    assert_eq!(st, StatusCode::CREATED);
    let ch_id = ch["id"].as_str().unwrap().to_string();
    let cfg = ch["config_json"].as_str().unwrap();
    assert!(cfg.contains("****9999") && !cfg.contains("supersecret"));

    let (st, ch_u) = patch_json(&app, &format!("/api/notification-channels/{ch_id}"), json!({ "name": "Phone ntfy renamed", "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome-test-2\",\"token\":\"  ****9999  \"}", "enabled": false })).await;
    assert_eq!(
        (st, ch_u["name"].as_str(), ch_u["enabled"].as_bool()),
        (StatusCode::OK, Some("Phone ntfy renamed"), Some(false))
    );
    assert!(ch_u["config_json"].as_str().unwrap().contains("****9999"));
    let raw_ch = state
        .store_arc()
        .lock()
        .unwrap()
        .get_notification_channel(ch_id.parse().unwrap())
        .unwrap()
        .unwrap();
    assert!(
        raw_ch.config_json.contains("tk_supersecret_9999")
            && !raw_ch.config_json.contains("****9999")
    );

    let (st, check1) = post_json(
        &app,
        "/api/alerts/check",
        json!({ "notify": false, "sync_feeds": false }),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(check1["new_alerts"].as_u64().unwrap() >= 1);
    let (st, check2) = post_json(
        &app,
        "/api/alerts/check",
        json!({ "notify": false, "sync_feeds": false }),
    )
    .await;
    assert_eq!(
        (st, check2["new_alerts"].as_u64()),
        (StatusCode::OK, Some(0))
    );

    let (st, alerts_b) = get_json(&app, "/api/alerts").await;
    assert_eq!(st, StatusCode::OK);
    assert!(alerts_b["unread_count"].as_u64().unwrap() >= 1);
    let alert_id = alerts_b["alerts"][0]["id"].as_str().unwrap();
    let (st, r1) = post_empty(&app, &format!("/api/alerts/{alert_id}/read")).await;
    assert_eq!((st, r1["marked"].as_u64()), (StatusCode::OK, Some(1)));
    let (st, ra) = post_empty(&app, "/api/alerts/read-all").await;
    assert_eq!((st, ra["unread_count"].as_u64()), (StatusCode::OK, Some(0)));

    let (st, dg) = get_json(&app, "/api/alerts/digest?days=7").await;
    assert_eq!(
        (
            st,
            dg["digest"]["held"]["catalysts"].as_array().unwrap().len()
        ),
        (StatusCode::OK, 1)
    );
    let md = dg["markdown"].as_str().unwrap();
    assert!(md.contains("Portfolio Holdings") && md.contains("VKTX"));

    assert_eq!(
        put_json(
            &app,
            "/api/settings",
            json!({ "weekly_digest_timezone": "Not/A_Zone" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (st, sb) = put_json(&app, "/api/settings", json!({ "weekly_digest_day": "monday", "weekly_digest_time": "08:30", "weekly_digest_timezone": "Europe/Lisbon", "price_spike_held_pct": "12" })).await;
    assert_eq!(
        (
            st,
            sb["weekly_digest_timezone"]["value"].as_str(),
            sb["price_spike_held_pct"]["value"].as_str()
        ),
        (StatusCode::OK, Some("Europe/Lisbon"), Some("12"))
    );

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
    let md_text = String::from_utf8(
        to_bytes(md_resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        md_text.contains("# VKTX — Viking Therapeutics (NASDAQ)")
            && md_text.contains("Phase 3 VANQUISH readout")
            && md_text.contains("FDA Grants Fast Track Designation")
    );

    let (st, jd) = get_json(&app, &format!("/api/assets/{aid}/dossier?format=json")).await;
    assert_eq!(
        (
            st,
            jd["asset"]["ticker"].as_str(),
            jd["catalysts"].as_array().unwrap().len(),
            jd["press_releases"].as_array().unwrap().len()
        ),
        (StatusCode::OK, Some("VKTX"), 1, 1)
    );
    assert_eq!(
        delete_json(&app, &format!("/api/notification-channels/{ch_id}"))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn phase_6e_pr6_review_regressions() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_setting("sec_user_agent", "TomeTest test@example.com")
        .unwrap();
    let portfolio = store.get_or_create_default_portfolio().unwrap();
    let vktx = stock("VKTX", "Viking Therapeutics");
    store.upsert_asset(&vktx).unwrap();
    let aid = vktx.id();
    store
        .upsert_transaction(
            &Transaction::new(
                portfolio.id(),
                aid,
                Utc::now().date_naive(),
                TransactionType::buy(dec!(10), dec!(40)).unwrap(),
                None,
            )
            .unwrap(),
        )
        .unwrap();

    let now = Utc::now();
    store
        .upsert_asset_external_id(&AssetExternalId {
            asset_id: aid,
            provider: PROVIDER_SEC_CIK.into(),
            external_id: "0001607678".into(),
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
    let app = router(
        AppState::new(store, sample_provider(), Duration::minutes(15)).with_research_services(
            ResearchServices {
                filings: mock as Arc<dyn FilingsProvider>,
                ..ResearchServices::default()
            },
        ),
    );

    let (st, pol) = put_json(&app, "/api/alert-policies", json!({ "policies": [
        { "alert_kind": "sec_material_8k", "held_mode": "instant_push", "watchlist_mode": "in_app" },
        { "alert_kind": "fund_13f_update", "held_mode": "weekly_digest", "watchlist_mode": "off" }
    ] })).await;
    assert_eq!(st, StatusCode::OK);
    let ps = pol["policies"].as_array().unwrap();
    assert!(
        ps.iter()
            .any(|p| p["alert_kind"] == "sec_material_8k" && p["watchlist_mode"] == "in_app")
    );
    assert!(
        ps.iter()
            .any(|p| p["alert_kind"] == "fund_13f_update" && p["watchlist_mode"] == "off")
    );

    assert_eq!(post_json(&app, "/api/notification-channels", json!({ "name": "Bad masked", "kind": "ntfy", "config_json": "{\"server_url\":\"https://ntfy.sh\",\"topic\":\"tome\",\"token\":\"****9999\"}", "enabled": true })).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        put_json(
            &app,
            "/api/settings",
            json!({ "price_spike_held_pct": "25", "weekly_digest_timezone": "Invalid/Zone" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_ne!(
        get_json(&app, "/api/settings").await.1["price_spike_held_pct"]["value"],
        "25"
    );
    assert_eq!(
        put_json(&app, "/api/settings", json!({ "pr_keywords": " , , , " }))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );

    let (st, canon) = put_json(
        &app,
        "/api/settings",
        json!({ "weekly_digest_day": "MONDAY", "weekly_digest_time": "8:5" }),
    )
    .await;
    assert_eq!(
        (
            st,
            canon["weekly_digest_day"]["value"].as_str(),
            canon["weekly_digest_time"]["value"].as_str()
        ),
        (StatusCode::OK, Some("monday"), Some("08:05"))
    );
    assert_eq!(
        get_json(&app, "/api/alerts/digest?days=0").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get_json(&app, "/api/alerts/digest?days=91").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        put_json(
            &app,
            &format!("/api/assets/{aid}/feed"),
            json!({ "ir_rss_url": "http://127.0.0.1:8080/rss" })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        put_json(
            &app,
            &format!("/api/assets/{aid}/feed"),
            json!({ "ir_rss_url": "https://cafe.de/rss" })
        )
        .await
        .0,
        StatusCode::OK
    );

    assert_eq!(
        post_json(&app, &format!("/api/assets/{aid}/filings/sync"), json!({}))
            .await
            .0,
        StatusCode::OK
    );
    let (st, chk) = post_json(
        &app,
        "/api/alerts/check",
        json!({ "notify": false, "sync_feeds": false }),
    )
    .await;
    assert_eq!((st, chk["new_alerts"].as_u64()), (StatusCode::OK, Some(0)));
}
