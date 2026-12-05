use std::collections::HashMap;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, Row, params};

use crate::domain::asset::Asset;
use crate::domain::research::{
    AnalystAction, AnalystRating, AssetThesis, Conviction, NoteCategory, ResearchNote,
    ThesisStance, Watchlist,
};
use crate::ids::{AnalystRatingId, AssetId, ResearchNoteId, WatchlistId};

use super::{DEFAULT_WATCHLIST_NAME, StorageError, Store, invalid, parse_optional_decimal};

impl Store {
    // ---- Multiple Watchlists ----

    pub fn list_watchlists(&self) -> Result<Vec<Watchlist>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, position, created_at
             FROM watchlists
             ORDER BY position, created_at, id",
        )?;
        let rows = stmt.query_map([], Self::read_watchlist_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn get_watchlist(&self, id: WatchlistId) -> Result<Option<Watchlist>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, name, position, created_at FROM watchlists WHERE id = ?1",
                params![id.to_string()],
                Self::read_watchlist_row,
            )
            .optional()?
            .transpose()
    }

    pub fn get_or_create_default_watchlist(&self) -> Result<Watchlist, StorageError> {
        let existing = self.list_watchlists()?;
        if let Some(first) = existing.into_iter().next() {
            return Ok(first);
        }
        self.create_watchlist(DEFAULT_WATCHLIST_NAME)
    }

    pub fn create_watchlist(&self, name: &str) -> Result<Watchlist, StorageError> {
        let trimmed = name.trim();
        let next_pos: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM watchlists",
            [],
            |row| row.get(0),
        )?;
        let wl = Watchlist {
            id: WatchlistId::new(),
            name: trimmed.to_string(),
            position: next_pos,
            created_at: Utc::now(),
        };
        self.conn.execute(
            "INSERT INTO watchlists (id, name, position, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                wl.id.to_string(),
                wl.name,
                wl.position,
                wl.created_at.to_rfc3339()
            ],
        )?;
        Ok(wl)
    }

    pub fn rename_watchlist(&self, id: WatchlistId, name: &str) -> Result<bool, StorageError> {
        let updated = self.conn.execute(
            "UPDATE watchlists SET name = ?2 WHERE id = ?1",
            params![id.to_string(), name.trim()],
        )?;
        Ok(updated > 0)
    }

    pub fn delete_watchlist(&self, id: WatchlistId) -> Result<bool, StorageError> {
        let deleted = self.conn.execute(
            "DELETE FROM watchlists WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(deleted > 0)
    }

    pub fn count_watchlist_members(&self) -> Result<HashMap<WatchlistId, usize>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT watchlist_id, COUNT(*) FROM watchlist_members GROUP BY watchlist_id",
        )?;
        let rows = stmt.query_map([], |row| {
            let id_str: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((id_str, count))
        })?;
        let mut counts = HashMap::new();
        for row in rows {
            let (id_str, count) = row?;
            let id = WatchlistId::from_str(&id_str).map_err(invalid)?;
            counts.insert(id, count.max(0) as usize);
        }
        Ok(counts)
    }

    pub fn list_watchlist_members(
        &self,
        watchlist_id: WatchlistId,
    ) -> Result<Vec<Asset>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.ticker, a.exchange, a.name, a.currency, a.asset_type,
                    a.yahoo_symbol, a.isin, a.sector, a.industry, a.country
             FROM watchlist_members w
             JOIN assets a ON a.id = w.asset_id
             WHERE w.watchlist_id = ?1
             ORDER BY w.position, w.added_at",
        )?;
        let rows = stmt.query_map(params![watchlist_id.to_string()], Self::read_asset_row)?;
        rows.map(|row| row?).collect()
    }

    pub fn add_watchlist_member(
        &self,
        watchlist_id: WatchlistId,
        asset_id: AssetId,
    ) -> Result<(), StorageError> {
        let next_pos: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM watchlist_members WHERE watchlist_id = ?1",
            params![watchlist_id.to_string()],
            |row| row.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO watchlist_members (watchlist_id, asset_id, position, added_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(watchlist_id, asset_id) DO NOTHING",
            params![
                watchlist_id.to_string(),
                asset_id.to_string(),
                next_pos,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn remove_watchlist_member(
        &self,
        watchlist_id: WatchlistId,
        asset_id: AssetId,
    ) -> Result<bool, StorageError> {
        let deleted = self.conn.execute(
            "DELETE FROM watchlist_members WHERE watchlist_id = ?1 AND asset_id = ?2",
            params![watchlist_id.to_string(), asset_id.to_string()],
        )?;
        Ok(deleted > 0)
    }

    fn read_watchlist_row(row: &Row<'_>) -> rusqlite::Result<Result<Watchlist, StorageError>> {
        let id_str: String = row.get(0)?;
        let name: String = row.get(1)?;
        let position: i64 = row.get(2)?;
        let created_str: String = row.get(3)?;

        Ok((|| {
            let id = WatchlistId::from_str(&id_str).map_err(invalid)?;
            let created_at = DateTime::parse_from_rfc3339(&created_str)
                .map_err(invalid)?
                .with_timezone(&Utc);
            Ok(Watchlist {
                id,
                name,
                position,
                created_at,
            })
        })())
    }

    // ---- Living Thesis ----

    pub fn get_thesis(&self, asset_id: AssetId) -> Result<Option<AssetThesis>, StorageError> {
        self.conn
            .query_row(
                "SELECT asset_id, stance, conviction, fair_value, body_md, updated_at
                 FROM asset_theses
                 WHERE asset_id = ?1",
                params![asset_id.to_string()],
                Self::read_thesis_row,
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_thesis(&self, thesis: &AssetThesis) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO asset_theses (asset_id, stance, conviction, fair_value, body_md, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(asset_id) DO UPDATE SET
                stance = excluded.stance,
                conviction = excluded.conviction,
                fair_value = excluded.fair_value,
                body_md = excluded.body_md,
                updated_at = excluded.updated_at",
            params![
                thesis.asset_id.to_string(),
                thesis.stance.as_str(),
                thesis.conviction.as_str(),
                thesis.fair_value.map(|v| v.to_string()),
                thesis.body_md,
                thesis.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn list_theses(&self) -> Result<Vec<AssetThesis>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, stance, conviction, fair_value, body_md, updated_at
             FROM asset_theses
             ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], Self::read_thesis_row)?;
        rows.map(|r| r?).collect()
    }

    fn read_thesis_row(row: &Row<'_>) -> rusqlite::Result<Result<AssetThesis, StorageError>> {
        let asset_id_str: String = row.get(0)?;
        let stance_str: String = row.get(1)?;
        let conviction_str: String = row.get(2)?;
        let fair_value_str: Option<String> = row.get(3)?;
        let body_md: String = row.get(4)?;
        let updated_str: String = row.get(5)?;

        Ok((|| {
            let asset_id = AssetId::from_str(&asset_id_str).map_err(invalid)?;
            let stance = ThesisStance::from_str(&stance_str).map_err(invalid)?;
            let conviction = Conviction::from_str(&conviction_str).map_err(invalid)?;
            let fair_value = parse_optional_decimal(fair_value_str)?;
            let updated_at = DateTime::parse_from_rfc3339(&updated_str)
                .map_err(invalid)?
                .with_timezone(&Utc);
            Ok(AssetThesis {
                asset_id,
                stance,
                conviction,
                fair_value,
                body_md,
                updated_at,
            })
        })())
    }

    // ---- Dated Research Journal ----

    pub fn list_research_notes(
        &self,
        asset_id: AssetId,
        category: Option<NoteCategory>,
    ) -> Result<Vec<ResearchNote>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, asset_id, note_date, category, title, body_md,
                    filing_accession, program_id, catalyst_id, created_at, updated_at
             FROM research_notes
             WHERE asset_id = ?1
               AND (?2 IS NULL OR category = ?2)
             ORDER BY note_date DESC, id DESC",
        )?;
        let rows = stmt.query_map(
            params![asset_id.to_string(), category.map(|c| c.as_str())],
            Self::read_research_note_row,
        )?;
        rows.map(|r| r?).collect()
    }

    pub fn get_research_note(
        &self,
        id: ResearchNoteId,
    ) -> Result<Option<ResearchNote>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, asset_id, note_date, category, title, body_md,
                        filing_accession, program_id, catalyst_id, created_at, updated_at
                 FROM research_notes
                 WHERE id = ?1",
                params![id.to_string()],
                Self::read_research_note_row,
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_research_note(&self, note: &ResearchNote) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO research_notes (
                id, asset_id, note_date, category, title, body_md,
                filing_accession, program_id, catalyst_id, created_at, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                note_date = excluded.note_date,
                category = excluded.category,
                title = excluded.title,
                body_md = excluded.body_md,
                filing_accession = excluded.filing_accession,
                program_id = excluded.program_id,
                catalyst_id = excluded.catalyst_id,
                updated_at = excluded.updated_at",
            params![
                note.id.to_string(),
                note.asset_id.to_string(),
                note.note_date.to_string(),
                note.category.as_str(),
                note.title,
                note.body_md,
                note.filing_accession,
                note.program_id,
                note.catalyst_id,
                note.created_at.to_rfc3339(),
                note.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_research_note(&self, id: ResearchNoteId) -> Result<bool, StorageError> {
        let deleted = self.conn.execute(
            "DELETE FROM research_notes WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(deleted > 0)
    }

    pub fn count_research_notes_by_asset(&self) -> Result<HashMap<AssetId, usize>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT asset_id, COUNT(*) FROM research_notes GROUP BY asset_id")?;
        let rows = stmt.query_map([], |row| {
            let id_str: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((id_str, count))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (id_str, count) = row?;
            let id = AssetId::from_str(&id_str).map_err(invalid)?;
            out.insert(id, count.max(0) as usize);
        }
        Ok(out)
    }

    fn read_research_note_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<ResearchNote, StorageError>> {
        let id_str: String = row.get(0)?;
        let asset_id_str: String = row.get(1)?;
        let note_date_str: String = row.get(2)?;
        let category_str: String = row.get(3)?;
        let title: String = row.get(4)?;
        let body_md: String = row.get(5)?;
        let filing_accession: Option<String> = row.get(6)?;
        let program_id: Option<String> = row.get(7)?;
        let catalyst_id: Option<String> = row.get(8)?;
        let created_str: String = row.get(9)?;
        let updated_str: String = row.get(10)?;

        Ok((|| {
            let id = ResearchNoteId::from_str(&id_str).map_err(invalid)?;
            let asset_id = AssetId::from_str(&asset_id_str).map_err(invalid)?;
            let note_date = NaiveDate::from_str(&note_date_str).map_err(invalid)?;
            let category = NoteCategory::from_str(&category_str).map_err(invalid)?;
            let created_at = DateTime::parse_from_rfc3339(&created_str)
                .map_err(invalid)?
                .with_timezone(&Utc);
            let updated_at = DateTime::parse_from_rfc3339(&updated_str)
                .map_err(invalid)?
                .with_timezone(&Utc);
            Ok(ResearchNote {
                id,
                asset_id,
                note_date,
                category,
                title,
                body_md,
                filing_accession,
                program_id,
                catalyst_id,
                created_at,
                updated_at,
            })
        })())
    }

    // ---- Analyst Ratings ----

    pub fn list_analyst_ratings(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<AnalystRating>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, asset_id, firm, rating, action, price_target, prior_price_target,
                    rating_date, source, external_id, notes, created_at
             FROM analyst_ratings
             WHERE asset_id = ?1
             ORDER BY rating_date DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![asset_id.to_string()], Self::read_analyst_rating_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn upsert_analyst_rating(&self, rating: &AnalystRating) -> Result<(), StorageError> {
        if let Some(ext_id) = rating.external_id.as_deref() {
            // Upsert by (asset_id, source, external_id) when populated by an external provider
            // without overwriting unrelated manual rows.
            self.conn.execute(
                "INSERT INTO analyst_ratings (
                    id, asset_id, firm, rating, action, price_target, prior_price_target,
                    rating_date, source, external_id, notes, created_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(asset_id, source, external_id) WHERE external_id IS NOT NULL DO UPDATE SET
                    firm = excluded.firm,
                    rating = excluded.rating,
                    action = excluded.action,
                    price_target = excluded.price_target,
                    prior_price_target = excluded.prior_price_target,
                    rating_date = excluded.rating_date,
                    notes = excluded.notes",
                params![
                    rating.id.to_string(),
                    rating.asset_id.to_string(),
                    rating.firm,
                    rating.rating,
                    rating.action.as_str(),
                    rating.price_target.map(|v| v.to_string()),
                    rating.prior_price_target.map(|v| v.to_string()),
                    rating.rating_date.to_string(),
                    rating.source,
                    ext_id,
                    rating.notes,
                    rating.created_at.to_rfc3339(),
                ],
            )?;
        } else {
            self.conn.execute(
                "INSERT INTO analyst_ratings (
                    id, asset_id, firm, rating, action, price_target, prior_price_target,
                    rating_date, source, external_id, notes, created_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?11)
                 ON CONFLICT(id) DO UPDATE SET
                    firm = excluded.firm,
                    rating = excluded.rating,
                    action = excluded.action,
                    price_target = excluded.price_target,
                    prior_price_target = excluded.prior_price_target,
                    rating_date = excluded.rating_date,
                    notes = excluded.notes",
                params![
                    rating.id.to_string(),
                    rating.asset_id.to_string(),
                    rating.firm,
                    rating.rating,
                    rating.action.as_str(),
                    rating.price_target.map(|v| v.to_string()),
                    rating.prior_price_target.map(|v| v.to_string()),
                    rating.rating_date.to_string(),
                    rating.source,
                    rating.notes,
                    rating.created_at.to_rfc3339(),
                ],
            )?;
        }
        Ok(())
    }

    pub fn delete_analyst_rating(&self, id: AnalystRatingId) -> Result<bool, StorageError> {
        let deleted = self.conn.execute(
            "DELETE FROM analyst_ratings WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(deleted > 0)
    }

    pub fn count_analyst_ratings_by_asset(&self) -> Result<HashMap<AssetId, usize>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT asset_id, COUNT(*) FROM analyst_ratings GROUP BY asset_id")?;
        let rows = stmt.query_map([], |row| {
            let id_str: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((id_str, count))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (id_str, count) = row?;
            let id = AssetId::from_str(&id_str).map_err(invalid)?;
            out.insert(id, count.max(0) as usize);
        }
        Ok(out)
    }

    fn read_analyst_rating_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<AnalystRating, StorageError>> {
        let id_str: String = row.get(0)?;
        let asset_id_str: String = row.get(1)?;
        let firm: String = row.get(2)?;
        let rating: String = row.get(3)?;
        let action_str: String = row.get(4)?;
        let pt_str: Option<String> = row.get(5)?;
        let prior_pt_str: Option<String> = row.get(6)?;
        let date_str: String = row.get(7)?;
        let source: String = row.get(8)?;
        let external_id: Option<String> = row.get(9)?;
        let notes: Option<String> = row.get(10)?;
        let created_str: String = row.get(11)?;

        Ok((|| {
            let id = AnalystRatingId::from_str(&id_str).map_err(invalid)?;
            let asset_id = AssetId::from_str(&asset_id_str).map_err(invalid)?;
            let action = AnalystAction::from_str(&action_str).map_err(invalid)?;
            let price_target = parse_optional_decimal(pt_str)?;
            let prior_price_target = parse_optional_decimal(prior_pt_str)?;
            let rating_date = NaiveDate::from_str(&date_str).map_err(invalid)?;
            let created_at = DateTime::parse_from_rfc3339(&created_str)
                .map_err(invalid)?
                .with_timezone(&Utc);
            Ok(AnalystRating {
                id,
                asset_id,
                firm,
                rating,
                action,
                price_target,
                prior_price_target,
                rating_date,
                source,
                external_id,
                notes,
                created_at,
            })
        })())
    }

    // ---- App Settings ----

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_settings(&self) -> Result<HashMap<String, String>, StorageError> {
        let mut stmt = self.conn.prepare("SELECT key, value FROM app_settings")?;
        let rows = stmt.query_map([], |row| {
            let k: String = row.get(0)?;
            let v: String = row.get(1)?;
            Ok((k, v))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (k, v) = row?;
            out.insert(k, v);
        }
        Ok(out)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<bool, StorageError> {
        let deleted = self
            .conn
            .execute("DELETE FROM app_settings WHERE key = ?1", params![key])?;
        Ok(deleted > 0)
    }

    pub fn apply_settings_batch(
        &self,
        updates: &[(&str, Option<String>)],
    ) -> Result<(), StorageError> {
        if updates.is_empty() {
            return Ok(());
        }
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        for (key, value) in updates {
            match value {
                Some(v) => {
                    tx.execute(
                        "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                        params![key, v],
                    )?;
                }
                None => {
                    tx.execute("DELETE FROM app_settings WHERE key = ?1", params![key])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}
