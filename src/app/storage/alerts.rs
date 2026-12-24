use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::{
    OptionalExtension, Row, Transaction, TransactionBehavior, params, params_from_iter,
};

use crate::domain::alerts::{
    AlertKind, AlertPolicy, AssetFeed, NewResearchAlert, NotificationChannel,
    NotificationChannelKind, PressRelease, ResearchAlert, default_alert_policies,
};
use crate::ids::{AssetId, NotificationChannelId, ResearchAlertId};

use super::{StorageError, Store, col_bool, col_dt, col_opt_dt, col_opt_parse, col_parse};

#[derive(Debug, Clone, Default)]
pub struct AlertFilter {
    pub unread_only: bool,
    pub kind: Option<AlertKind>,
    pub scope: Option<crate::domain::alerts::AlertScope>,
    pub asset_id: Option<AssetId>,
    pub limit: Option<usize>,
}

const ALERT_COLS: &str = "id, asset_id, fund_id, scope, dedupe_key, kind, delivery_mode, severity, title, body, link_target, triggered_at, read_at, notified_at";
const CHAN_COLS: &str =
    "id, name, kind, config_json, enabled, last_sent_at, last_error, created_at, updated_at";

impl Store {
    pub fn get_asset_feed(&self, asset_id: AssetId) -> Result<Option<AssetFeed>, StorageError> {
        self.query_opt("SELECT asset_id, ir_rss_url, last_pr_synced_at, updated_at FROM asset_feeds WHERE asset_id = ?1", params![asset_id.to_string()], row_to_asset_feed)
    }

    pub fn upsert_asset_feed(
        &self,
        asset_id: AssetId,
        ir_rss_url: Option<&str>,
    ) -> Result<AssetFeed, StorageError> {
        let now = Utc::now();
        let cleaned = ir_rss_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let existing_sync = self
            .get_asset_feed(asset_id)?
            .and_then(|f| f.last_pr_synced_at);
        self.conn.execute(
            "INSERT INTO asset_feeds (asset_id, ir_rss_url, last_pr_synced_at, updated_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(asset_id) DO UPDATE SET ir_rss_url = excluded.ir_rss_url, updated_at = excluded.updated_at",
            params![asset_id.to_string(), cleaned.as_deref(), existing_sync.map(|dt| dt.to_rfc3339()), now.to_rfc3339()],
        )?;
        Ok(AssetFeed {
            asset_id,
            ir_rss_url: cleaned,
            last_pr_synced_at: existing_sync,
            updated_at: now,
        })
    }

    pub fn save_press_releases(
        &self,
        asset_id: AssetId,
        prs: &[PressRelease],
    ) -> Result<(bool, Vec<PressRelease>), StorageError> {
        let now = Utc::now();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let prev_synced: Option<String> = tx
            .query_row(
                "SELECT last_pr_synced_at FROM asset_feeds WHERE asset_id = ?1",
                params![asset_id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let mut existing_titles: HashSet<String> = {
            let mut stmt = tx.prepare("SELECT title FROM press_releases WHERE asset_id = ?1")?;
            let titles: Vec<String> = stmt
                .query_map(params![asset_id.to_string()], |r| r.get(0))?
                .filter_map(Result::ok)
                .collect();
            titles
                .into_iter()
                .map(|t| crate::app::research_providers::press_releases::normalize_title_key(&t))
                .collect()
        };
        let mut newly_inserted = Vec::new();
        {
            let mut stmt = tx.prepare("INSERT OR IGNORE INTO press_releases (asset_id, guid, source, title, url, published_at, is_material_pr, fetched_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)")?;
            for pr in prs {
                let title_key =
                    crate::app::research_providers::press_releases::normalize_title_key(&pr.title);
                if !title_key.is_empty() && existing_titles.contains(&title_key) {
                    continue;
                }
                if stmt.execute(params![
                    asset_id.to_string(),
                    &pr.guid,
                    &pr.source,
                    &pr.title,
                    pr.url.as_deref(),
                    pr.published_at.to_rfc3339(),
                    i64::from(pr.is_material_pr),
                    pr.fetched_at.to_rfc3339()
                ])? > 0
                {
                    if !title_key.is_empty() {
                        existing_titles.insert(title_key);
                    }
                    newly_inserted.push(pr.clone());
                }
            }
        }
        let now_str = now.to_rfc3339();
        tx.execute(
            "INSERT INTO asset_feeds (asset_id, ir_rss_url, last_pr_synced_at, updated_at) VALUES (?1, NULL, ?2, ?2)
             ON CONFLICT(asset_id) DO UPDATE SET last_pr_synced_at = excluded.last_pr_synced_at, updated_at = excluded.updated_at",
            params![asset_id.to_string(), &now_str],
        )?;
        tx.commit()?;
        Ok((prev_synced.is_none(), newly_inserted))
    }

    pub fn list_press_releases(
        &self,
        asset_id: AssetId,
        limit: usize,
    ) -> Result<Vec<PressRelease>, StorageError> {
        self.query_all(
            "SELECT asset_id, guid, source, title, url, published_at, is_material_pr, fetched_at FROM press_releases WHERE asset_id = ?1 ORDER BY published_at DESC LIMIT ?2",
            params![asset_id.to_string(), limit.min(500) as i64],
            row_to_press_release,
        )
    }

    pub fn list_alert_policies(&self) -> Result<Vec<AlertPolicy>, StorageError> {
        let rows = self.query_all(
            "SELECT alert_kind, held_mode, watchlist_mode FROM alert_policies",
            [],
            |r| {
                let alert_kind = col_parse::<AlertKind>(r, 0)?;
                Ok((
                    alert_kind,
                    AlertPolicy {
                        alert_kind,
                        held_mode: col_parse(r, 1)?,
                        watchlist_mode: col_parse(r, 2)?,
                    },
                ))
            },
        )?;
        let mut stored: HashMap<_, _> = rows.into_iter().collect();
        Ok(default_alert_policies()
            .into_iter()
            .map(|def| stored.remove(&def.alert_kind).unwrap_or(def))
            .collect())
    }

    pub fn upsert_alert_policies(&self, policies: &[AlertPolicy]) -> Result<(), StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare("INSERT INTO alert_policies (alert_kind, held_mode, watchlist_mode) VALUES (?1,?2,?3) ON CONFLICT(alert_kind) DO UPDATE SET held_mode = excluded.held_mode, watchlist_mode = excluded.watchlist_mode")?;
            for p in policies {
                stmt.execute(params![
                    p.alert_kind.as_str(),
                    p.held_mode.as_str(),
                    p.watchlist_mode.as_str()
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_notification_channels(&self) -> Result<Vec<NotificationChannel>, StorageError> {
        self.query_all(
            &format!("SELECT {CHAN_COLS} FROM notification_channels ORDER BY created_at ASC"),
            [],
            row_to_channel,
        )
    }

    pub fn get_notification_channel(
        &self,
        id: NotificationChannelId,
    ) -> Result<Option<NotificationChannel>, StorageError> {
        self.query_opt(
            &format!("SELECT {CHAN_COLS} FROM notification_channels WHERE id = ?1"),
            params![id.to_string()],
            row_to_channel,
        )
    }

    pub fn create_notification_channel(
        &self,
        name: &str,
        kind: NotificationChannelKind,
        config_json: &str,
        enabled: bool,
    ) -> Result<NotificationChannel, StorageError> {
        let (now, id) = (Utc::now(), NotificationChannelId::new());
        let now_str = now.to_rfc3339();
        self.conn.execute(
            "INSERT INTO notification_channels (id, name, kind, config_json, enabled, last_sent_at, last_error, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,NULL,NULL,?6,?6)",
            params![id.to_string(), name.trim(), kind.as_str(), config_json, i64::from(enabled), &now_str],
        )?;
        Ok(NotificationChannel {
            id,
            name: name.trim().into(),
            kind,
            config_json: config_json.into(),
            enabled,
            last_sent_at: None,
            last_error: None,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn update_notification_channel(
        &self,
        id: NotificationChannelId,
        name: &str,
        config_json: &str,
        enabled: bool,
    ) -> Result<Option<NotificationChannel>, StorageError> {
        let changed = self.conn.execute(
            "UPDATE notification_channels SET name = ?2, config_json = ?3, enabled = ?4, updated_at = ?5 WHERE id = ?1",
            params![id.to_string(), name.trim(), config_json, i64::from(enabled), Utc::now().to_rfc3339()],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_notification_channel(id)
    }

    pub fn delete_notification_channel(
        &self,
        id: NotificationChannelId,
    ) -> Result<bool, StorageError> {
        self.delete_by_key("notification_channels", "id", &id.to_string())
    }

    pub fn record_channel_delivery(
        &self,
        id: NotificationChannelId,
        sent_at: Option<DateTime<Utc>>,
        error: Option<&str>,
    ) -> Result<(), StorageError> {
        if let Some(ts) = sent_at {
            self.conn.execute("UPDATE notification_channels SET last_sent_at = ?2, last_error = NULL WHERE id = ?1", params![id.to_string(), ts.to_rfc3339()])?;
        } else {
            self.conn.execute(
                "UPDATE notification_channels SET last_error = ?2 WHERE id = ?1",
                params![id.to_string(), error],
            )?;
        }
        Ok(())
    }

    pub fn insert_alerts_deduped(
        &self,
        candidates: &[NewResearchAlert],
    ) -> Result<Vec<ResearchAlert>, StorageError> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut inserted = Vec::new();
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO research_alerts (id, asset_id, fund_id, scope, dedupe_key, kind, delivery_mode, severity, title, body, link_target, triggered_at, read_at, notified_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,NULL,NULL)",
            )?;
            for cand in candidates {
                let id = ResearchAlertId::new();
                if stmt.execute(params![
                    id.to_string(),
                    cand.asset_id.map(|a| a.to_string()),
                    cand.fund_id.map(|f| f.to_string()),
                    cand.scope.as_str(),
                    &cand.dedupe_key,
                    cand.kind.as_str(),
                    cand.delivery_mode.as_str(),
                    cand.severity.as_str(),
                    &cand.title,
                    &cand.body,
                    cand.link_target.as_deref(),
                    cand.triggered_at.to_rfc3339(),
                ])? > 0
                {
                    inserted.push(ResearchAlert {
                        id,
                        asset_id: cand.asset_id,
                        fund_id: cand.fund_id,
                        scope: cand.scope,
                        dedupe_key: cand.dedupe_key.clone(),
                        kind: cand.kind,
                        delivery_mode: cand.delivery_mode,
                        severity: cand.severity,
                        title: cand.title.clone(),
                        body: cand.body.clone(),
                        link_target: cand.link_target.clone(),
                        triggered_at: cand.triggered_at,
                        read_at: None,
                        notified_at: None,
                    });
                }
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_research_alerts(
        &self,
        filter: &AlertFilter,
    ) -> Result<Vec<ResearchAlert>, StorageError> {
        let mut sql = format!("SELECT {ALERT_COLS} FROM research_alerts WHERE 1=1");
        let mut vals: Vec<String> = Vec::new();
        if filter.unread_only {
            sql.push_str(" AND read_at IS NULL");
        }
        if let Some(v) = filter.kind {
            vals.push(v.as_str().into());
            sql.push_str(&format!(" AND kind = ?{}", vals.len()));
        }
        if let Some(v) = filter.scope {
            vals.push(v.as_str().into());
            sql.push_str(&format!(" AND scope = ?{}", vals.len()));
        }
        if let Some(v) = filter.asset_id {
            vals.push(v.to_string());
            sql.push_str(&format!(" AND asset_id = ?{}", vals.len()));
        }
        sql.push_str(&format!(
            " ORDER BY triggered_at DESC, id DESC LIMIT {}",
            filter.limit.unwrap_or(100).min(500)
        ));
        self.query_all(&sql, params_from_iter(vals.iter()), row_to_research_alert)
    }

    pub fn count_unread_alerts(&self) -> Result<usize, StorageError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM research_alerts WHERE read_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    pub fn mark_alert_read(&self, id: ResearchAlertId) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "UPDATE research_alerts SET read_at = COALESCE(read_at, ?2) WHERE id = ?1",
            params![id.to_string(), Utc::now().to_rfc3339()],
        )? > 0)
    }

    pub fn mark_all_alerts_read(&self) -> Result<usize, StorageError> {
        Ok(self.conn.execute(
            "UPDATE research_alerts SET read_at = ?1 WHERE read_at IS NULL",
            params![Utc::now().to_rfc3339()],
        )?)
    }

    pub fn mark_alerts_notified(&self, ids: &[ResearchAlertId]) -> Result<(), StorageError> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = Utc::now().to_rfc3339();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        {
            let mut stmt =
                tx.prepare("UPDATE research_alerts SET notified_at = ?2 WHERE id = ?1")?;
            for id in ids {
                stmt.execute(params![id.to_string(), &now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_pending_digest_alerts(&self) -> Result<Vec<ResearchAlert>, StorageError> {
        let sql = format!(
            "SELECT {ALERT_COLS} FROM research_alerts WHERE delivery_mode = 'weekly_digest' AND notified_at IS NULL ORDER BY triggered_at DESC, id DESC LIMIT 200"
        );
        self.query_all(&sql, [], row_to_research_alert)
    }
}

fn row_to_asset_feed(r: &Row<'_>) -> Result<AssetFeed, StorageError> {
    Ok(AssetFeed {
        asset_id: col_parse(r, 0)?,
        ir_rss_url: r.get(1)?,
        last_pr_synced_at: col_opt_dt(r, 2)?,
        updated_at: col_dt(r, 3)?,
    })
}

fn row_to_press_release(r: &Row<'_>) -> Result<PressRelease, StorageError> {
    Ok(PressRelease {
        asset_id: col_parse(r, 0)?,
        guid: r.get(1)?,
        source: r.get(2)?,
        title: r.get(3)?,
        url: r.get(4)?,
        published_at: col_dt(r, 5)?,
        is_material_pr: col_bool(r, 6)?,
        fetched_at: col_dt(r, 7)?,
    })
}

fn row_to_channel(r: &Row<'_>) -> Result<NotificationChannel, StorageError> {
    Ok(NotificationChannel {
        id: col_parse(r, 0)?,
        name: r.get(1)?,
        kind: col_parse(r, 2)?,
        config_json: r.get(3)?,
        enabled: col_bool(r, 4)?,
        last_sent_at: col_opt_dt(r, 5)?,
        last_error: r.get(6)?,
        created_at: col_dt(r, 7)?,
        updated_at: col_dt(r, 8)?,
    })
}

fn row_to_research_alert(r: &Row<'_>) -> Result<ResearchAlert, StorageError> {
    Ok(ResearchAlert {
        id: col_parse(r, 0)?,
        asset_id: col_opt_parse(r, 1)?,
        fund_id: col_opt_parse(r, 2)?,
        scope: col_parse(r, 3)?,
        dedupe_key: r.get(4)?,
        kind: col_parse(r, 5)?,
        delivery_mode: col_parse(r, 6)?,
        severity: col_parse(r, 7)?,
        title: r.get(8)?,
        body: r.get(9)?,
        link_target: r.get(10)?,
        triggered_at: col_dt(r, 11)?,
        read_at: col_opt_dt(r, 12)?,
        notified_at: col_opt_dt(r, 13)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::alerts::{AlertDeliveryMode, AlertScope, AlertSeverity};
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};

    #[test]
    fn migration_v10_seeds_default_policies_and_supports_deduped_alerts() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(
            store.list_alert_policies().unwrap().len(),
            AlertKind::ALL.len()
        );
        let asset = Asset::new(
            Ticker::new("VKTX"),
            "Viking Therapeutics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset).unwrap();
        let cand = NewResearchAlert {
            asset_id: Some(asset.id()),
            fund_id: None,
            scope: AlertScope::Held,
            dedupe_key: "pr:vktx:1".into(),
            kind: AlertKind::PressRelease,
            delivery_mode: AlertDeliveryMode::InstantPush,
            severity: AlertSeverity::Critical,
            title: "[HELD] VKTX PR".into(),
            body: "Phase 3 readout positive".into(),
            link_target: Some(format!("ticker:{}:filings", asset.id())),
            triggered_at: Utc::now(),
        };
        let first = store
            .insert_alerts_deduped(std::slice::from_ref(&cand))
            .unwrap();
        assert_eq!(first.len(), 1);
        assert!(store.insert_alerts_deduped(&[cand]).unwrap().is_empty());
        assert_eq!(store.count_unread_alerts().unwrap(), 1);
        assert!(store.mark_alert_read(first[0].id).unwrap());
        assert_eq!(store.count_unread_alerts().unwrap(), 0);
    }

    #[test]
    fn press_releases_first_sync_detection_and_channels_crud() {
        let store = Store::open_in_memory().unwrap();
        let asset = Asset::new(
            Ticker::new("CRNX"),
            "Crinetics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset).unwrap();
        let now = Utc::now();
        let pr = PressRelease {
            asset_id: asset.id(),
            guid: "g-1".into(),
            source: "GlobeNewswire".into(),
            title: "FDA Approves Drug".into(),
            url: Some("https://example.com".into()),
            published_at: now,
            is_material_pr: true,
            fetched_at: now,
        };
        let (first, ins) = store
            .save_press_releases(asset.id(), std::slice::from_ref(&pr))
            .unwrap();
        assert!((first, ins.len()) == (true, 1));
        assert_eq!(
            store
                .save_press_releases(asset.id(), &[pr])
                .unwrap()
                .1
                .len(),
            0
        );
        let dup = PressRelease {
            asset_id: asset.id(),
            guid: "gnews-opaque-guid-999".into(),
            source: "Company IR".into(),
            title: "FDA Approves Drug!".into(),
            url: Some("https://ir.crinetics.com/pr/1".into()),
            published_at: now,
            is_material_pr: true,
            fetched_at: now,
        };
        assert_eq!(
            store.save_press_releases(asset.id(), &[dup]).unwrap(),
            (false, vec![])
        );
        assert_eq!(store.list_press_releases(asset.id(), 10).unwrap().len(), 1);
        let ch = store
            .create_notification_channel(
                "My ntfy",
                NotificationChannelKind::Ntfy,
                r#"{"topic":"tome"}"#,
                true,
            )
            .unwrap();
        assert_eq!(store.list_notification_channels().unwrap().len(), 1);
        store
            .record_channel_delivery(ch.id, Some(Utc::now()), None)
            .unwrap();
        assert!(
            store
                .get_notification_channel(ch.id)
                .unwrap()
                .unwrap()
                .last_sent_at
                .is_some()
        );
        assert!(store.delete_notification_channel(ch.id).unwrap());
    }
}
