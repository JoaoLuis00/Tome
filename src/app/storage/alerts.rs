//! SQLite persistence for Phase 6E: asset IR feeds, press releases, alert
//! policies, notification channels, and research alerts.

use std::str::FromStr;

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

use crate::domain::alerts::{
    AlertDeliveryMode, AlertKind, AlertPolicy, AlertScope, AlertSeverity, AssetFeed,
    NewResearchAlert, NotificationChannel, NotificationChannelKind, PressRelease, ResearchAlert,
    default_alert_policies,
};
use crate::ids::{AssetId, NotificationChannelId, ResearchAlertId, TrackedFundId};

use super::{StorageError, Store, invalid};

/// Query filters for listing persisted research alerts.
#[derive(Debug, Clone, Default)]
pub struct AlertFilter {
    pub unread_only: bool,
    pub kind: Option<AlertKind>,
    pub scope: Option<AlertScope>,
    pub asset_id: Option<AssetId>,
    pub limit: Option<usize>,
}

impl Store {
    // -----------------------------------------------------------------------
    // Asset Feeds & Press Releases
    // -----------------------------------------------------------------------

    pub fn get_asset_feed(&self, asset_id: AssetId) -> Result<Option<AssetFeed>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, ir_rss_url, last_pr_synced_at, updated_at
             FROM asset_feeds WHERE asset_id = ?1",
        )?;
        stmt.query_row(params![asset_id.to_string()], row_to_asset_feed)
            .optional()
            .map_err(StorageError::from)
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
            "INSERT INTO asset_feeds (asset_id, ir_rss_url, last_pr_synced_at, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(asset_id) DO UPDATE SET
                 ir_rss_url = excluded.ir_rss_url,
                 updated_at = excluded.updated_at",
            params![
                asset_id.to_string(),
                cleaned.as_deref(),
                existing_sync.map(|dt| dt.to_rfc3339()),
                now.to_rfc3339(),
            ],
        )?;

        Ok(AssetFeed {
            asset_id,
            ir_rss_url: cleaned,
            last_pr_synced_at: existing_sync,
            updated_at: now,
        })
    }

    /// Save fetched press releases in one `BEGIN IMMEDIATE` transaction and stamp
    /// `last_pr_synced_at`. Returns `(was_first_sync, newly_inserted_prs)`.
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
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        let was_first_sync = prev_synced.is_none();

        let mut existing_titles: std::collections::HashSet<String> = {
            let mut stmt = tx.prepare("SELECT title FROM press_releases WHERE asset_id = ?1")?;
            let rows =
                stmt.query_map(params![asset_id.to_string()], |row| row.get::<_, String>(0))?;
            rows.filter_map(Result::ok)
                .map(|t| crate::app::research_providers::press_releases::normalize_title_key(&t))
                .collect()
        };

        let mut newly_inserted = Vec::new();
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO press_releases
                    (asset_id, guid, source, title, url, published_at, is_material_pr, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for pr in prs {
                let title_key =
                    crate::app::research_providers::press_releases::normalize_title_key(&pr.title);
                if !title_key.is_empty() && existing_titles.contains(&title_key) {
                    continue;
                }
                let changed = stmt.execute(params![
                    asset_id.to_string(),
                    &pr.guid,
                    &pr.source,
                    &pr.title,
                    pr.url.as_deref(),
                    pr.published_at.to_rfc3339(),
                    i64::from(pr.is_material_pr),
                    pr.fetched_at.to_rfc3339(),
                ])?;
                if changed > 0 {
                    if !title_key.is_empty() {
                        existing_titles.insert(title_key);
                    }
                    newly_inserted.push(pr.clone());
                }
            }
        }

        let now_str = now.to_rfc3339();
        tx.execute(
            "INSERT INTO asset_feeds (asset_id, ir_rss_url, last_pr_synced_at, updated_at)
             VALUES (?1, NULL, ?2, ?2)
             ON CONFLICT(asset_id) DO UPDATE SET
                 last_pr_synced_at = excluded.last_pr_synced_at,
                 updated_at = excluded.updated_at",
            params![asset_id.to_string(), &now_str],
        )?;

        tx.commit()?;
        Ok((was_first_sync, newly_inserted))
    }

    pub fn list_press_releases(
        &self,
        asset_id: AssetId,
        limit: usize,
    ) -> Result<Vec<PressRelease>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, guid, source, title, url, published_at, is_material_pr, fetched_at
             FROM press_releases
             WHERE asset_id = ?1
             ORDER BY published_at DESC
             LIMIT ?2",
        )?;
        let limit = limit.min(500) as i64;
        let rows = stmt.query_map(params![asset_id.to_string(), limit], row_to_press_release)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    // -----------------------------------------------------------------------
    // Alert Policies
    // -----------------------------------------------------------------------

    pub fn list_alert_policies(&self) -> Result<Vec<AlertPolicy>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT alert_kind, held_mode, watchlist_mode FROM alert_policies")?;
        let rows = stmt.query_map([], |row| {
            let kind_s: String = row.get(0)?;
            let held_s: String = row.get(1)?;
            let watch_s: String = row.get(2)?;
            Ok((kind_s, held_s, watch_s))
        })?;

        let mut stored = std::collections::HashMap::new();
        for item in rows {
            let (kind_s, held_s, watch_s) = item?;
            let kind = AlertKind::from_str(&kind_s).map_err(invalid)?;
            let held_mode = AlertDeliveryMode::from_str(&held_s).map_err(invalid)?;
            let watchlist_mode = AlertDeliveryMode::from_str(&watch_s).map_err(invalid)?;
            stored.insert(
                kind,
                AlertPolicy {
                    alert_kind: kind,
                    held_mode,
                    watchlist_mode,
                },
            );
        }

        // Return in canonical blueprint order, backfilling defaults for any missing kind.
        let mut out = Vec::with_capacity(AlertKind::ALL.len());
        for def in default_alert_policies() {
            if let Some(p) = stored.remove(&def.alert_kind) {
                out.push(p);
            } else {
                out.push(def);
            }
        }
        Ok(out)
    }

    pub fn upsert_alert_policies(&self, policies: &[AlertPolicy]) -> Result<(), StorageError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO alert_policies (alert_kind, held_mode, watchlist_mode)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(alert_kind) DO UPDATE SET
                     held_mode = excluded.held_mode,
                     watchlist_mode = excluded.watchlist_mode",
            )?;
            for p in policies {
                stmt.execute(params![
                    p.alert_kind.as_str(),
                    p.held_mode.as_str(),
                    p.watchlist_mode.as_str(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Notification Channels
    // -----------------------------------------------------------------------

    pub fn list_notification_channels(&self) -> Result<Vec<NotificationChannel>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, config_json, enabled, last_sent_at, last_error, created_at, updated_at
             FROM notification_channels
             ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], row_to_channel)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    pub fn get_notification_channel(
        &self,
        id: NotificationChannelId,
    ) -> Result<Option<NotificationChannel>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, config_json, enabled, last_sent_at, last_error, created_at, updated_at
             FROM notification_channels
             WHERE id = ?1",
        )?;
        stmt.query_row(params![id.to_string()], row_to_channel)
            .optional()
            .map_err(StorageError::from)
    }

    pub fn create_notification_channel(
        &self,
        name: &str,
        kind: NotificationChannelKind,
        config_json: &str,
        enabled: bool,
    ) -> Result<NotificationChannel, StorageError> {
        let now = Utc::now();
        let id = NotificationChannelId::new();
        let now_str = now.to_rfc3339();
        self.conn.execute(
            "INSERT INTO notification_channels
                (id, name, kind, config_json, enabled, last_sent_at, last_error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, ?6, ?6)",
            params![
                id.to_string(),
                name.trim(),
                kind.as_str(),
                config_json,
                i64::from(enabled),
                &now_str,
            ],
        )?;
        Ok(NotificationChannel {
            id,
            name: name.trim().to_string(),
            kind,
            config_json: config_json.to_string(),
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
        let now = Utc::now();
        let changed = self.conn.execute(
            "UPDATE notification_channels
             SET name = ?2, config_json = ?3, enabled = ?4, updated_at = ?5
             WHERE id = ?1",
            params![
                id.to_string(),
                name.trim(),
                config_json,
                i64::from(enabled),
                now.to_rfc3339(),
            ],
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
        let changed = self.conn.execute(
            "DELETE FROM notification_channels WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(changed > 0)
    }

    pub fn record_channel_delivery(
        &self,
        id: NotificationChannelId,
        sent_at: Option<DateTime<Utc>>,
        error: Option<&str>,
    ) -> Result<(), StorageError> {
        if let Some(ts) = sent_at {
            self.conn.execute(
                "UPDATE notification_channels
                 SET last_sent_at = ?2, last_error = NULL
                 WHERE id = ?1",
                params![id.to_string(), ts.to_rfc3339()],
            )?;
        } else {
            self.conn.execute(
                "UPDATE notification_channels
                 SET last_error = ?2
                 WHERE id = ?1",
                params![id.to_string(), error],
            )?;
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Research Alerts
    // -----------------------------------------------------------------------

    /// Insert deduped alerts in one `BEGIN IMMEDIATE` transaction, returning only
    /// the alerts that were newly inserted (duplicate `dedupe_key`s are ignored).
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
                "INSERT OR IGNORE INTO research_alerts
                    (id, asset_id, fund_id, scope, dedupe_key, kind, delivery_mode, severity,
                     title, body, link_target, triggered_at, read_at, notified_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, NULL)",
            )?;
            for cand in candidates {
                let id = ResearchAlertId::new();
                let changed = stmt.execute(params![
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
                ])?;
                if changed > 0 {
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
        let mut sql = String::from(
            "SELECT id, asset_id, fund_id, scope, dedupe_key, kind, delivery_mode, severity,
                    title, body, link_target, triggered_at, read_at, notified_at
             FROM research_alerts WHERE 1=1",
        );
        let mut bind_values: Vec<String> = Vec::new();
        if filter.unread_only {
            sql.push_str(" AND read_at IS NULL");
        }
        if let Some(kind) = filter.kind {
            bind_values.push(kind.as_str().to_string());
            sql.push_str(&format!(" AND kind = ?{}", bind_values.len()));
        }
        if let Some(scope) = filter.scope {
            bind_values.push(scope.as_str().to_string());
            sql.push_str(&format!(" AND scope = ?{}", bind_values.len()));
        }
        if let Some(asset_id) = filter.asset_id {
            bind_values.push(asset_id.to_string());
            sql.push_str(&format!(" AND asset_id = ?{}", bind_values.len()));
        }
        let limit = filter.limit.unwrap_or(100).min(500);
        sql.push_str(&format!(
            " ORDER BY triggered_at DESC, id DESC LIMIT {limit}"
        ));

        let mut stmt = self.conn.prepare(&sql)?;
        let params_refs: Vec<&dyn rusqlite::ToSql> = bind_values
            .iter()
            .map(|v| v as &dyn rusqlite::ToSql)
            .collect();
        let rows = stmt.query_map(params_refs.as_slice(), row_to_research_alert)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    pub fn count_unread_alerts(&self) -> Result<usize, StorageError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM research_alerts WHERE read_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    pub fn mark_alert_read(&self, id: ResearchAlertId) -> Result<bool, StorageError> {
        let now = Utc::now().to_rfc3339();
        let changed = self.conn.execute(
            "UPDATE research_alerts SET read_at = COALESCE(read_at, ?2) WHERE id = ?1",
            params![id.to_string(), now],
        )?;
        Ok(changed > 0)
    }

    pub fn mark_all_alerts_read(&self) -> Result<usize, StorageError> {
        let now = Utc::now().to_rfc3339();
        let changed = self.conn.execute(
            "UPDATE research_alerts SET read_at = ?1 WHERE read_at IS NULL",
            params![now],
        )?;
        Ok(changed)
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

    /// List unnotified `WeeklyDigest`-routed alerts for inclusion in the next digest.
    pub fn list_pending_digest_alerts(&self) -> Result<Vec<ResearchAlert>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, asset_id, fund_id, scope, dedupe_key, kind, delivery_mode, severity,
                    title, body, link_target, triggered_at, read_at, notified_at
             FROM research_alerts
             WHERE delivery_mode = 'weekly_digest' AND notified_at IS NULL
             ORDER BY triggered_at DESC, id DESC
             LIMIT 200",
        )?;
        let rows = stmt.query_map([], row_to_research_alert)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }
}

// ---------------------------------------------------------------------------
// Row Parsers
// ---------------------------------------------------------------------------

fn row_to_asset_feed(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetFeed> {
    let asset_id_s: String = row.get(0)?;
    let ir_rss_url: Option<String> = row.get(1)?;
    let last_pr_s: Option<String> = row.get(2)?;
    let updated_s: String = row.get(3)?;
    Ok(AssetFeed {
        asset_id: AssetId::from_str(&asset_id_s).map_err(to_sql_err)?,
        ir_rss_url,
        last_pr_synced_at: last_pr_s.map(|s| parse_dt(&s)).transpose()?,
        updated_at: parse_dt(&updated_s)?,
    })
}

fn row_to_press_release(row: &rusqlite::Row<'_>) -> rusqlite::Result<PressRelease> {
    let asset_id_s: String = row.get(0)?;
    let guid: String = row.get(1)?;
    let source: String = row.get(2)?;
    let title: String = row.get(3)?;
    let url: Option<String> = row.get(4)?;
    let published_s: String = row.get(5)?;
    let is_mat: i64 = row.get(6)?;
    let fetched_s: String = row.get(7)?;
    Ok(PressRelease {
        asset_id: AssetId::from_str(&asset_id_s).map_err(to_sql_err)?,
        guid,
        source,
        title,
        url,
        published_at: parse_dt(&published_s)?,
        is_material_pr: is_mat != 0,
        fetched_at: parse_dt(&fetched_s)?,
    })
}

fn row_to_channel(row: &rusqlite::Row<'_>) -> rusqlite::Result<NotificationChannel> {
    let id_s: String = row.get(0)?;
    let name: String = row.get(1)?;
    let kind_s: String = row.get(2)?;
    let config_json: String = row.get(3)?;
    let enabled: i64 = row.get(4)?;
    let last_sent_s: Option<String> = row.get(5)?;
    let last_error: Option<String> = row.get(6)?;
    let created_s: String = row.get(7)?;
    let updated_s: String = row.get(8)?;
    Ok(NotificationChannel {
        id: NotificationChannelId::from_str(&id_s).map_err(to_sql_err)?,
        name,
        kind: NotificationChannelKind::from_str(&kind_s).map_err(to_sql_err)?,
        config_json,
        enabled: enabled != 0,
        last_sent_at: last_sent_s.map(|s| parse_dt(&s)).transpose()?,
        last_error,
        created_at: parse_dt(&created_s)?,
        updated_at: parse_dt(&updated_s)?,
    })
}

fn row_to_research_alert(row: &rusqlite::Row<'_>) -> rusqlite::Result<ResearchAlert> {
    let id_s: String = row.get(0)?;
    let asset_id_s: Option<String> = row.get(1)?;
    let fund_id_s: Option<String> = row.get(2)?;
    let scope_s: String = row.get(3)?;
    let dedupe_key: String = row.get(4)?;
    let kind_s: String = row.get(5)?;
    let mode_s: String = row.get(6)?;
    let sev_s: String = row.get(7)?;
    let title: String = row.get(8)?;
    let body: String = row.get(9)?;
    let link_target: Option<String> = row.get(10)?;
    let triggered_s: String = row.get(11)?;
    let read_s: Option<String> = row.get(12)?;
    let notified_s: Option<String> = row.get(13)?;

    Ok(ResearchAlert {
        id: ResearchAlertId::from_str(&id_s).map_err(to_sql_err)?,
        asset_id: asset_id_s
            .map(|s| AssetId::from_str(&s).map_err(to_sql_err))
            .transpose()?,
        fund_id: fund_id_s
            .map(|s| TrackedFundId::from_str(&s).map_err(to_sql_err))
            .transpose()?,
        scope: AlertScope::from_str(&scope_s).map_err(to_sql_err)?,
        dedupe_key,
        kind: AlertKind::from_str(&kind_s).map_err(to_sql_err)?,
        delivery_mode: AlertDeliveryMode::from_str(&mode_s).map_err(to_sql_err)?,
        severity: AlertSeverity::from_str(&sev_s).map_err(to_sql_err)?,
        title,
        body,
        link_target,
        triggered_at: parse_dt(&triggered_s)?,
        read_at: read_s.map(|s| parse_dt(&s)).transpose()?,
        notified_at: notified_s.map(|s| parse_dt(&s)).transpose()?,
    })
}

fn parse_dt(s: &str) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(to_sql_err)
}

fn to_sql_err(e: impl std::fmt::Display) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            e.to_string(),
        )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::asset::{Asset, AssetType, Currency, Ticker};

    #[test]
    fn migration_v10_seeds_default_policies_and_supports_deduped_alerts() {
        let store = Store::open_in_memory().unwrap();
        let policies = store.list_alert_policies().unwrap();
        assert_eq!(policies.len(), AlertKind::ALL.len());

        let asset = Asset::new(
            Ticker::new("VKTX"),
            "Viking Therapeutics",
            "NASDAQ",
            Currency::Usd,
            AssetType::Stock,
        );
        store.upsert_asset(&asset).unwrap();

        let now = Utc::now();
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
            triggered_at: now,
        };

        let first = store
            .insert_alerts_deduped(std::slice::from_ref(&cand))
            .unwrap();
        assert_eq!(first.len(), 1);
        let second = store.insert_alerts_deduped(&[cand]).unwrap();
        assert!(second.is_empty());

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

        let (first_sync, inserted) = store
            .save_press_releases(asset.id(), std::slice::from_ref(&pr))
            .unwrap();
        assert!(first_sync);
        assert_eq!(inserted.len(), 1);

        let (second_sync, inserted2) = store.save_press_releases(asset.id(), &[pr]).unwrap();
        assert!(!second_sync);
        assert!(inserted2.is_empty());

        // Cross-source duplicate: different GUID and punctuation, same normalized title -> skipped.
        let cross_source_dup = PressRelease {
            asset_id: asset.id(),
            guid: "gnews-opaque-guid-999".into(),
            source: "Company IR".into(),
            title: "FDA Approves Drug!".into(),
            url: Some("https://ir.crinetics.com/pr/1".into()),
            published_at: now,
            is_material_pr: true,
            fetched_at: now,
        };
        let (third_sync, inserted3) = store
            .save_press_releases(asset.id(), &[cross_source_dup])
            .unwrap();
        assert!(!third_sync);
        assert!(inserted3.is_empty());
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
