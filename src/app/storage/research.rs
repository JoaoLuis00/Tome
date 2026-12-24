use std::collections::HashMap;

use chrono::Utc;
use rusqlite::{OptionalExtension, Row, params};

use crate::domain::asset::Asset;
use crate::domain::research::{AnalystRating, AssetThesis, NoteCategory, ResearchNote, Watchlist};
use crate::ids::{AnalystRatingId, AssetId, ResearchNoteId, WatchlistId};

use super::{
    DEFAULT_WATCHLIST_NAME, StorageError, Store, col_date, col_dt, col_opt_dec, col_parse,
};

impl Store {
    pub fn list_watchlists(&self) -> Result<Vec<Watchlist>, StorageError> {
        self.query_all("SELECT id, name, position, created_at FROM watchlists ORDER BY position, created_at, id", [], Self::read_watchlist_row)
    }

    pub fn get_watchlist(&self, id: WatchlistId) -> Result<Option<Watchlist>, StorageError> {
        self.query_opt(
            "SELECT id, name, position, created_at FROM watchlists WHERE id = ?1",
            params![id.to_string()],
            Self::read_watchlist_row,
        )
    }

    pub fn get_or_create_default_watchlist(&self) -> Result<Watchlist, StorageError> {
        match self.list_watchlists()?.into_iter().next() {
            Some(first) => Ok(first),
            None => self.create_watchlist(DEFAULT_WATCHLIST_NAME),
        }
    }

    pub fn create_watchlist(&self, name: &str) -> Result<Watchlist, StorageError> {
        let next_pos: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM watchlists",
            [],
            |r| r.get(0),
        )?;
        let wl = Watchlist {
            id: WatchlistId::new(),
            name: name.trim().into(),
            position: next_pos,
            created_at: Utc::now(),
        };
        self.conn.execute(
            "INSERT INTO watchlists (id, name, position, created_at) VALUES (?1,?2,?3,?4)",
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
        Ok(self.conn.execute(
            "UPDATE watchlists SET name = ?2 WHERE id = ?1",
            params![id.to_string(), name.trim()],
        )? > 0)
    }

    pub fn delete_watchlist(&self, id: WatchlistId) -> Result<bool, StorageError> {
        self.delete_by_key("watchlists", "id", &id.to_string())
    }

    pub fn count_watchlist_members(&self) -> Result<HashMap<WatchlistId, usize>, StorageError> {
        let rows = self.query_all(
            "SELECT watchlist_id, COUNT(*) FROM watchlist_members GROUP BY watchlist_id",
            [],
            |r| {
                Ok((
                    col_parse::<WatchlistId>(r, 0)?,
                    r.get::<_, i64>(1)?.max(0) as usize,
                ))
            },
        )?;
        Ok(rows.into_iter().collect())
    }

    pub fn list_watchlist_members(
        &self,
        watchlist_id: WatchlistId,
    ) -> Result<Vec<Asset>, StorageError> {
        self.query_all(
            "SELECT a.id, a.ticker, a.exchange, a.name, a.currency, a.asset_type, a.yahoo_symbol, a.isin, a.sector, a.industry, a.country
             FROM watchlist_members w JOIN assets a ON a.id = w.asset_id WHERE w.watchlist_id = ?1 ORDER BY w.position, w.added_at",
            params![watchlist_id.to_string()],
            Self::read_asset_row,
        )
    }

    pub fn add_watchlist_member(
        &self,
        watchlist_id: WatchlistId,
        asset_id: AssetId,
    ) -> Result<(), StorageError> {
        let next_pos: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM watchlist_members WHERE watchlist_id = ?1",
            params![watchlist_id.to_string()],
            |r| r.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO watchlist_members (watchlist_id, asset_id, position, added_at) VALUES (?1,?2,?3,?4) ON CONFLICT(watchlist_id, asset_id) DO NOTHING",
            params![watchlist_id.to_string(), asset_id.to_string(), next_pos, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn remove_watchlist_member(
        &self,
        watchlist_id: WatchlistId,
        asset_id: AssetId,
    ) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "DELETE FROM watchlist_members WHERE watchlist_id = ?1 AND asset_id = ?2",
            params![watchlist_id.to_string(), asset_id.to_string()],
        )? > 0)
    }

    fn read_watchlist_row(r: &Row<'_>) -> Result<Watchlist, StorageError> {
        Ok(Watchlist {
            id: col_parse(r, 0)?,
            name: r.get(1)?,
            position: r.get(2)?,
            created_at: col_dt(r, 3)?,
        })
    }

    pub fn get_thesis(&self, asset_id: AssetId) -> Result<Option<AssetThesis>, StorageError> {
        self.query_opt("SELECT asset_id, stance, conviction, fair_value, body_md, updated_at FROM asset_theses WHERE asset_id = ?1", params![asset_id.to_string()], Self::read_thesis_row)
    }

    pub fn upsert_thesis(&self, thesis: &AssetThesis) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO asset_theses (asset_id, stance, conviction, fair_value, body_md, updated_at) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(asset_id) DO UPDATE SET stance = excluded.stance, conviction = excluded.conviction,
                fair_value = excluded.fair_value, body_md = excluded.body_md, updated_at = excluded.updated_at",
            params![thesis.asset_id.to_string(), thesis.stance.as_str(), thesis.conviction.as_str(), thesis.fair_value.map(|v| v.to_string()), thesis.body_md, thesis.updated_at.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn list_theses(&self) -> Result<Vec<AssetThesis>, StorageError> {
        self.query_all("SELECT asset_id, stance, conviction, fair_value, body_md, updated_at FROM asset_theses ORDER BY updated_at DESC", [], Self::read_thesis_row)
    }

    fn read_thesis_row(r: &Row<'_>) -> Result<AssetThesis, StorageError> {
        Ok(AssetThesis {
            asset_id: col_parse(r, 0)?,
            stance: col_parse(r, 1)?,
            conviction: col_parse(r, 2)?,
            fair_value: col_opt_dec(r, 3)?,
            body_md: r.get(4)?,
            updated_at: col_dt(r, 5)?,
        })
    }

    pub fn list_research_notes(
        &self,
        asset_id: AssetId,
        category: Option<NoteCategory>,
    ) -> Result<Vec<ResearchNote>, StorageError> {
        self.query_all(
            "SELECT id, asset_id, note_date, category, title, body_md, filing_accession, program_id, catalyst_id, created_at, updated_at
             FROM research_notes WHERE asset_id = ?1 AND (?2 IS NULL OR category = ?2) ORDER BY note_date DESC, id DESC",
            params![asset_id.to_string(), category.map(|c| c.as_str())],
            Self::read_research_note_row,
        )
    }

    pub fn get_research_note(
        &self,
        id: ResearchNoteId,
    ) -> Result<Option<ResearchNote>, StorageError> {
        self.query_opt(
            "SELECT id, asset_id, note_date, category, title, body_md, filing_accession, program_id, catalyst_id, created_at, updated_at FROM research_notes WHERE id = ?1",
            params![id.to_string()],
            Self::read_research_note_row,
        )
    }

    pub fn upsert_research_note(&self, note: &ResearchNote) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO research_notes (id, asset_id, note_date, category, title, body_md, filing_accession, program_id, catalyst_id, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(id) DO UPDATE SET note_date = excluded.note_date, category = excluded.category, title = excluded.title,
                body_md = excluded.body_md, filing_accession = excluded.filing_accession, program_id = excluded.program_id,
                catalyst_id = excluded.catalyst_id, updated_at = excluded.updated_at",
            params![
                note.id.to_string(), note.asset_id.to_string(), note.note_date.to_string(), note.category.as_str(),
                note.title, note.body_md, note.filing_accession, note.program_id, note.catalyst_id,
                note.created_at.to_rfc3339(), note.updated_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_research_note(&self, id: ResearchNoteId) -> Result<bool, StorageError> {
        self.delete_by_key("research_notes", "id", &id.to_string())
    }

    pub fn count_research_notes_by_asset(&self) -> Result<HashMap<AssetId, usize>, StorageError> {
        let rows = self.query_all(
            "SELECT asset_id, COUNT(*) FROM research_notes GROUP BY asset_id",
            [],
            |r| {
                Ok((
                    col_parse::<AssetId>(r, 0)?,
                    r.get::<_, i64>(1)?.max(0) as usize,
                ))
            },
        )?;
        Ok(rows.into_iter().collect())
    }

    fn read_research_note_row(r: &Row<'_>) -> Result<ResearchNote, StorageError> {
        Ok(ResearchNote {
            id: col_parse(r, 0)?,
            asset_id: col_parse(r, 1)?,
            note_date: col_date(r, 2)?,
            category: col_parse(r, 3)?,
            title: r.get(4)?,
            body_md: r.get(5)?,
            filing_accession: r.get(6)?,
            program_id: r.get(7)?,
            catalyst_id: r.get(8)?,
            created_at: col_dt(r, 9)?,
            updated_at: col_dt(r, 10)?,
        })
    }

    pub fn list_analyst_ratings(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<AnalystRating>, StorageError> {
        self.query_all(
            "SELECT id, asset_id, firm, rating, action, price_target, prior_price_target, rating_date, source, external_id, notes, created_at
             FROM analyst_ratings WHERE asset_id = ?1 ORDER BY rating_date DESC, id DESC",
            params![asset_id.to_string()],
            Self::read_analyst_rating_row,
        )
    }

    pub fn upsert_analyst_rating(&self, rating: &AnalystRating) -> Result<(), StorageError> {
        let (pt, prior) = (
            rating.price_target.map(|v| v.to_string()),
            rating.prior_price_target.map(|v| v.to_string()),
        );
        if let Some(ext_id) = rating.external_id.as_deref() {
            self.conn.execute(
                "INSERT INTO analyst_ratings (id, asset_id, firm, rating, action, price_target, prior_price_target, rating_date, source, external_id, notes, created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
                 ON CONFLICT(asset_id, source, external_id) WHERE external_id IS NOT NULL DO UPDATE SET
                    firm = excluded.firm, rating = excluded.rating, action = excluded.action, price_target = excluded.price_target,
                    prior_price_target = excluded.prior_price_target, rating_date = excluded.rating_date, notes = excluded.notes",
                params![rating.id.to_string(), rating.asset_id.to_string(), rating.firm, rating.rating, rating.action.as_str(), pt, prior, rating.rating_date.to_string(), rating.source, ext_id, rating.notes, rating.created_at.to_rfc3339()],
            )?;
        } else {
            self.conn.execute(
                "INSERT INTO analyst_ratings (id, asset_id, firm, rating, action, price_target, prior_price_target, rating_date, source, external_id, notes, created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,NULL,?10,?11)
                 ON CONFLICT(id) DO UPDATE SET firm = excluded.firm, rating = excluded.rating, action = excluded.action, price_target = excluded.price_target,
                    prior_price_target = excluded.prior_price_target, rating_date = excluded.rating_date, notes = excluded.notes",
                params![rating.id.to_string(), rating.asset_id.to_string(), rating.firm, rating.rating, rating.action.as_str(), pt, prior, rating.rating_date.to_string(), rating.source, rating.notes, rating.created_at.to_rfc3339()],
            )?;
        }
        Ok(())
    }

    pub fn delete_analyst_rating(&self, id: AnalystRatingId) -> Result<bool, StorageError> {
        self.delete_by_key("analyst_ratings", "id", &id.to_string())
    }

    pub fn count_analyst_ratings_by_asset(&self) -> Result<HashMap<AssetId, usize>, StorageError> {
        let rows = self.query_all(
            "SELECT asset_id, COUNT(*) FROM analyst_ratings GROUP BY asset_id",
            [],
            |r| {
                Ok((
                    col_parse::<AssetId>(r, 0)?,
                    r.get::<_, i64>(1)?.max(0) as usize,
                ))
            },
        )?;
        Ok(rows.into_iter().collect())
    }

    fn read_analyst_rating_row(r: &Row<'_>) -> Result<AnalystRating, StorageError> {
        Ok(AnalystRating {
            id: col_parse(r, 0)?,
            asset_id: col_parse(r, 1)?,
            firm: r.get(2)?,
            rating: r.get(3)?,
            action: col_parse(r, 4)?,
            price_target: col_opt_dec(r, 5)?,
            prior_price_target: col_opt_dec(r, 6)?,
            rating_date: col_date(r, 7)?,
            source: r.get(8)?,
            external_id: r.get(9)?,
            notes: r.get(10)?,
            created_at: col_dt(r, 11)?,
        })
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .map_err(StorageError::from)
    }

    pub fn list_settings(&self) -> Result<HashMap<String, String>, StorageError> {
        Ok(self
            .query_all("SELECT key, value FROM app_settings", [], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .into_iter()
            .collect())
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.conn.execute("INSERT INTO app_settings (key, value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value])?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<bool, StorageError> {
        self.delete_by_key("app_settings", "key", key)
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
                Some(v) => tx.execute("INSERT INTO app_settings (key, value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, v])?,
                None => tx.execute("DELETE FROM app_settings WHERE key = ?1", params![key])?,
            };
        }
        tx.commit()?;
        Ok(())
    }
}
