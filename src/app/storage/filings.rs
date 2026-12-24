//! Phase 6B SQLite persistence: external vendor IDs, SEC EDGAR filings,
//! biotech XBRL financials + pro-forma overrides, and bulk matrix helpers.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use rust_decimal::Decimal;

use crate::domain::research::{
    AssetExternalId, BiotechFinancials, CachedSecFilingDocument, FilingCategory, SecFiling,
    SecFilingDocument, SecFilingDocumentMeta,
};
use crate::engine::portfolio_engine::build_holdings;
use crate::ids::AssetId;
use crate::research_data::XbrlFinancialsSnapshot;

use super::{StorageError, Store, invalid, parse_optional_decimal};

impl Store {
    // ---- Asset External IDs (vendor-agnostic, e.g. sec_cik) ----

    pub fn get_asset_external_id(
        &self,
        asset_id: AssetId,
        provider: &str,
    ) -> Result<Option<AssetExternalId>, StorageError> {
        self.conn
            .query_row(
                "SELECT asset_id, provider, external_id, metadata_json, synced_at
                 FROM asset_external_ids
                 WHERE asset_id = ?1 AND provider = ?2",
                params![asset_id.to_string(), provider],
                Self::read_external_id_row,
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_asset_external_id(&self, ext: &AssetExternalId) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO asset_external_ids (asset_id, provider, external_id, metadata_json, synced_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(asset_id, provider) DO UPDATE SET
                external_id = excluded.external_id,
                metadata_json = excluded.metadata_json,
                synced_at = excluded.synced_at",
            params![
                ext.asset_id.to_string(),
                ext.provider,
                ext.external_id,
                ext.metadata_json,
                ext.synced_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn delete_asset_external_id(
        &self,
        asset_id: AssetId,
        provider: &str,
    ) -> Result<bool, StorageError> {
        let rows = self.conn.execute(
            "DELETE FROM asset_external_ids WHERE asset_id = ?1 AND provider = ?2",
            params![asset_id.to_string(), provider],
        )?;
        Ok(rows > 0)
    }

    pub fn list_asset_external_ids_by_provider(
        &self,
        provider: &str,
    ) -> Result<HashMap<AssetId, AssetExternalId>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, provider, external_id, metadata_json, synced_at
             FROM asset_external_ids
             WHERE provider = ?1",
        )?;
        let rows = stmt.query_map(params![provider], Self::read_external_id_row)?;
        let mut map = HashMap::new();
        for row in rows {
            let ext = row??;
            map.insert(ext.asset_id, ext);
        }
        Ok(map)
    }

    fn read_external_id_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<AssetExternalId, StorageError>> {
        let asset_raw: String = row.get(0)?;
        let provider: String = row.get(1)?;
        let external_id: String = row.get(2)?;
        let metadata_json: Option<String> = row.get(3)?;
        let synced_raw: String = row.get(4)?;

        Ok((|| {
            let asset_id = AssetId::from_str(&asset_raw).map_err(invalid)?;
            let synced_at = DateTime::parse_from_rfc3339(&synced_raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(invalid)?;
            Ok(AssetExternalId {
                asset_id,
                provider,
                external_id,
                metadata_json,
                synced_at,
            })
        })())
    }

    // ---- SEC Filings ----

    pub fn list_sec_filings(
        &self,
        asset_id: AssetId,
        category: Option<FilingCategory>,
        limit: Option<usize>,
    ) -> Result<Vec<SecFiling>, StorageError> {
        let lim = limit.unwrap_or(500).min(1000) as i64;
        match category {
            Some(cat) => {
                let mut stmt = self.conn.prepare(
                    "SELECT asset_id, accession_number, form_type, category, filing_date,
                            report_date, primary_document, description, sec_url, source, items_json
                     FROM sec_filings
                     WHERE asset_id = ?1 AND category = ?2
                     ORDER BY filing_date DESC, accession_number DESC
                     LIMIT ?3",
                )?;
                let rows = stmt.query_map(
                    params![asset_id.to_string(), cat.as_str(), lim],
                    Self::read_sec_filing_row,
                )?;
                rows.map(|r| r?).collect()
            }
            None => {
                let mut stmt = self.conn.prepare(
                    "SELECT asset_id, accession_number, form_type, category, filing_date,
                            report_date, primary_document, description, sec_url, source, items_json
                     FROM sec_filings
                     WHERE asset_id = ?1
                     ORDER BY filing_date DESC, accession_number DESC
                     LIMIT ?2",
                )?;
                let rows = stmt.query_map(
                    params![asset_id.to_string(), lim],
                    Self::read_sec_filing_row,
                )?;
                rows.map(|r| r?).collect()
            }
        }
    }

    /// Bulk-load SEC filings grouped by `AssetId` (for O(1) matrix/forensics assembly).
    pub fn list_all_sec_filings_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<SecFiling>>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, accession_number, form_type, category, filing_date,
                    report_date, primary_document, description, sec_url, source, items_json
             FROM sec_filings
             ORDER BY filing_date DESC, accession_number DESC",
        )?;
        let rows = stmt.query_map([], Self::read_sec_filing_row)?;
        let mut map: HashMap<AssetId, Vec<SecFiling>> = HashMap::new();
        for row in rows {
            let f = row??;
            map.entry(f.asset_id).or_default().push(f);
        }
        Ok(map)
    }

    /// Commits a batch of filings in a single `BEGIN IMMEDIATE` transaction,
    /// returning the count of newly inserted rows.
    pub fn upsert_sec_filings_batch(&self, filings: &[SecFiling]) -> Result<usize, StorageError> {
        if filings.is_empty() {
            return Ok(0);
        }

        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut check_stmt =
            tx.prepare("SELECT 1 FROM sec_filings WHERE asset_id = ?1 AND accession_number = ?2")?;
        let mut upsert_stmt = tx.prepare(
            "INSERT INTO sec_filings (
                asset_id, accession_number, form_type, category, filing_date,
                report_date, primary_document, description, sec_url, source, items_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(asset_id, accession_number) DO UPDATE SET
                form_type = excluded.form_type,
                category = excluded.category,
                filing_date = excluded.filing_date,
                report_date = excluded.report_date,
                primary_document = excluded.primary_document,
                description = excluded.description,
                sec_url = excluded.sec_url,
                source = excluded.source,
                items_json = excluded.items_json",
        )?;

        let mut inserted = 0usize;
        for f in filings {
            let aid = f.asset_id.to_string();
            let exists: Option<i64> = check_stmt
                .query_row(params![&aid, &f.accession_number], |row| row.get(0))
                .optional()?;
            if exists.is_none() {
                inserted += 1;
            }
            let items_json = serde_json::to_string(&f.items).unwrap_or_else(|_| "[]".to_string());
            upsert_stmt.execute(params![
                aid,
                f.accession_number,
                f.form_type,
                f.category.as_str(),
                f.filing_date.format("%Y-%m-%d").to_string(),
                f.report_date.map(|d| d.format("%Y-%m-%d").to_string()),
                f.primary_document,
                f.description,
                f.sec_url,
                f.source,
                items_json,
            ])?;
        }
        drop(check_stmt);
        drop(upsert_stmt);
        tx.commit()?;
        Ok(inserted)
    }

    pub fn delete_sec_filings_for_asset(&self, asset_id: AssetId) -> Result<usize, StorageError> {
        let aid = asset_id.to_string();
        self.conn.execute(
            "DELETE FROM sec_filing_documents WHERE asset_id = ?1",
            params![&aid],
        )?;
        let rows = self
            .conn
            .execute("DELETE FROM sec_filings WHERE asset_id = ?1", params![aid])?;
        Ok(rows)
    }

    pub fn get_sec_filing_by_accession(
        &self,
        asset_id: AssetId,
        accession_number: &str,
    ) -> Result<Option<SecFiling>, StorageError> {
        self.conn
            .query_row(
                "SELECT asset_id, accession_number, form_type, category, filing_date,
                        report_date, primary_document, description, sec_url, source, items_json
                 FROM sec_filings
                 WHERE asset_id = ?1 AND accession_number = ?2",
                params![asset_id.to_string(), accession_number.trim()],
                Self::read_sec_filing_row,
            )
            .optional()?
            .transpose()
    }

    /// Upsert a batch of cached SEC filing / exhibit plain-text documents in a
    /// single `BEGIN IMMEDIATE` transaction, returning newly inserted row count.
    pub fn upsert_sec_filing_documents_batch(
        &self,
        docs: &[SecFilingDocument],
    ) -> Result<usize, StorageError> {
        if docs.is_empty() {
            return Ok(0);
        }

        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut check_stmt = tx.prepare(
            "SELECT 1 FROM sec_filing_documents
             WHERE asset_id = ?1 AND accession_number = ?2 AND doc_role = ?3",
        )?;
        let mut upsert_stmt = tx.prepare(
            "INSERT INTO sec_filing_documents (
                asset_id, accession_number, doc_role, doc_type, filename,
                description, sec_url, plain_text, char_count, excerpt, fetched_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(asset_id, accession_number, doc_role) DO UPDATE SET
                doc_type = excluded.doc_type,
                filename = excluded.filename,
                description = excluded.description,
                sec_url = excluded.sec_url,
                plain_text = excluded.plain_text,
                char_count = excluded.char_count,
                excerpt = excluded.excerpt,
                fetched_at = excluded.fetched_at",
        )?;

        let mut inserted = 0usize;
        for d in docs {
            let aid = d.asset_id.to_string();
            let exists: Option<i64> = check_stmt
                .query_row(params![&aid, &d.accession_number, &d.doc_role], |row| {
                    row.get(0)
                })
                .optional()?;
            if exists.is_none() {
                inserted += 1;
            }
            upsert_stmt.execute(params![
                aid,
                d.accession_number,
                d.doc_role,
                d.doc_type,
                d.filename,
                d.description,
                d.sec_url,
                d.plain_text,
                i64::try_from(d.char_count).unwrap_or(i64::MAX),
                d.excerpt,
                d.fetched_at.to_rfc3339(),
            ])?;
        }
        drop(check_stmt);
        drop(upsert_stmt);
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_sec_filing_document_metas(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<SecFilingDocumentMeta>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT d.asset_id, d.accession_number, d.doc_role, d.doc_type, d.filename,
                    d.description, d.sec_url, d.char_count, d.excerpt, d.fetched_at,
                    f.filing_date, f.form_type
             FROM sec_filing_documents d
             LEFT JOIN sec_filings f
               ON f.asset_id = d.asset_id AND f.accession_number = d.accession_number
             WHERE d.asset_id = ?1
             ORDER BY COALESCE(f.filing_date, '') DESC, d.accession_number DESC, d.doc_role ASC",
        )?;
        let rows = stmt.query_map(
            params![asset_id.to_string()],
            Self::read_sec_filing_document_meta_row,
        )?;
        rows.map(|r| r?).collect()
    }

    pub fn list_sec_filing_documents_for_accession(
        &self,
        asset_id: AssetId,
        accession_number: &str,
    ) -> Result<Vec<SecFilingDocument>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, accession_number, doc_role, doc_type, filename,
                    description, sec_url, plain_text, char_count, excerpt, fetched_at
             FROM sec_filing_documents
             WHERE asset_id = ?1 AND accession_number = ?2
             ORDER BY CASE doc_role
                        WHEN 'ex99_1' THEN 0
                        WHEN 'ex99_2' THEN 1
                        WHEN 'business_summary' THEN 2
                        WHEN 'primary' THEN 3
                        ELSE 4
                      END, doc_role ASC",
        )?;
        let rows = stmt.query_map(
            params![asset_id.to_string(), accession_number.trim()],
            Self::read_sec_filing_document_row,
        )?;
        rows.map(|r| r?).collect()
    }

    pub fn list_sec_filing_documents_for_asset(
        &self,
        asset_id: AssetId,
        limit: Option<usize>,
    ) -> Result<Vec<SecFilingDocument>, StorageError> {
        let lim = limit.unwrap_or(200).min(1000) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT d.asset_id, d.accession_number, d.doc_role, d.doc_type, d.filename,
                    d.description, d.sec_url, d.plain_text, d.char_count, d.excerpt, d.fetched_at
             FROM sec_filing_documents d
             LEFT JOIN sec_filings f
               ON f.asset_id = d.asset_id AND f.accession_number = d.accession_number
             WHERE d.asset_id = ?1
             ORDER BY COALESCE(f.filing_date, '') DESC, d.accession_number DESC,
                      CASE d.doc_role
                        WHEN 'ex99_1' THEN 0
                        WHEN 'ex99_2' THEN 1
                        WHEN 'business_summary' THEN 2
                        WHEN 'primary' THEN 3
                        ELSE 4
                      END, d.doc_role ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![asset_id.to_string(), lim],
            Self::read_sec_filing_document_row,
        )?;
        rows.map(|r| r?).collect()
    }

    /// Lists cached SEC documents for a single asset joined with parent filing date & form type.
    pub fn list_cached_sec_filing_documents(
        &self,
        asset_id: AssetId,
        limit: Option<usize>,
    ) -> Result<Vec<CachedSecFilingDocument>, StorageError> {
        let lim = limit.unwrap_or(50).min(500) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT d.asset_id, d.accession_number, d.doc_role, d.doc_type, d.filename,
                    d.description, d.sec_url, d.plain_text, d.char_count, d.excerpt, d.fetched_at,
                    f.filing_date, f.form_type
             FROM sec_filing_documents d
             LEFT JOIN sec_filings f
               ON f.asset_id = d.asset_id AND f.accession_number = d.accession_number
             WHERE d.asset_id = ?1
             ORDER BY COALESCE(f.filing_date, '') DESC, d.accession_number DESC,
                      CASE d.doc_role
                        WHEN 'ex99_1' THEN 0
                        WHEN 'ex99_2' THEN 1
                        WHEN 'business_summary' THEN 2
                        WHEN 'primary' THEN 3
                        ELSE 4
                      END, d.doc_role ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![asset_id.to_string(), lim],
            Self::read_cached_sec_filing_document_row,
        )?;
        rows.map(|r| r?).collect()
    }

    /// Bulk-loads all cached SEC documents joined with parent filing metadata, grouped by `AssetId`.
    pub fn list_all_cached_sec_filing_documents_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<CachedSecFilingDocument>>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT d.asset_id, d.accession_number, d.doc_role, d.doc_type, d.filename,
                    d.description, d.sec_url, d.plain_text, d.char_count, d.excerpt, d.fetched_at,
                    f.filing_date, f.form_type
             FROM sec_filing_documents d
             LEFT JOIN sec_filings f
               ON f.asset_id = d.asset_id AND f.accession_number = d.accession_number
             ORDER BY d.asset_id ASC, COALESCE(f.filing_date, '') DESC, d.accession_number DESC",
        )?;
        let rows = stmt.query_map([], Self::read_cached_sec_filing_document_row)?;
        let mut map: HashMap<AssetId, Vec<CachedSecFilingDocument>> = HashMap::new();
        for row in rows {
            let item = row??;
            map.entry(item.document.asset_id).or_default().push(item);
        }
        Ok(map)
    }

    pub fn cached_sec_document_accessions(
        &self,
        asset_id: AssetId,
    ) -> Result<HashSet<String>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT accession_number FROM sec_filing_documents WHERE asset_id = ?1",
        )?;
        let rows = stmt.query_map(params![asset_id.to_string()], |row| row.get::<_, String>(0))?;
        let mut set = HashSet::new();
        for row in rows {
            set.insert(row?);
        }
        Ok(set)
    }

    fn read_sec_filing_document_meta_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<SecFilingDocumentMeta, StorageError>> {
        let asset_raw: String = row.get(0)?;
        let accession_number: String = row.get(1)?;
        let doc_role: String = row.get(2)?;
        let doc_type: String = row.get(3)?;
        let filename: String = row.get(4)?;
        let description: Option<String> = row.get(5)?;
        let sec_url: String = row.get(6)?;
        let char_count_raw: i64 = row.get(7)?;
        let excerpt: String = row.get(8)?;
        let fetched_raw: String = row.get(9)?;
        let filing_date_raw: Option<String> = row.get(10)?;
        let form_type: Option<String> = row.get(11)?;

        Ok((|| {
            let asset_id = AssetId::from_str(&asset_raw).map_err(invalid)?;
            let char_count = usize::try_from(char_count_raw.max(0)).unwrap_or(0);
            let fetched_at = DateTime::parse_from_rfc3339(&fetched_raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(invalid)?;
            let filing_date = filing_date_raw
                .map(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(invalid))
                .transpose()?;
            Ok(SecFilingDocumentMeta {
                asset_id,
                accession_number,
                doc_role,
                doc_type,
                filename,
                description,
                sec_url,
                char_count,
                excerpt,
                fetched_at,
                filing_date,
                form_type,
            })
        })())
    }

    fn read_sec_filing_document_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<SecFilingDocument, StorageError>> {
        let asset_raw: String = row.get(0)?;
        let accession_number: String = row.get(1)?;
        let doc_role: String = row.get(2)?;
        let doc_type: String = row.get(3)?;
        let filename: String = row.get(4)?;
        let description: Option<String> = row.get(5)?;
        let sec_url: String = row.get(6)?;
        let plain_text: String = row.get(7)?;
        let char_count_raw: i64 = row.get(8)?;
        let excerpt: String = row.get(9)?;
        let fetched_raw: String = row.get(10)?;

        Ok((|| {
            let asset_id = AssetId::from_str(&asset_raw).map_err(invalid)?;
            let char_count = usize::try_from(char_count_raw.max(0)).unwrap_or(0);
            let fetched_at = DateTime::parse_from_rfc3339(&fetched_raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(invalid)?;
            Ok(SecFilingDocument {
                asset_id,
                accession_number,
                doc_role,
                doc_type,
                filename,
                description,
                sec_url,
                plain_text,
                char_count,
                excerpt,
                fetched_at,
            })
        })())
    }

    fn read_cached_sec_filing_document_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<CachedSecFilingDocument, StorageError>> {
        let doc_res = Self::read_sec_filing_document_row(row)?;
        let filing_date_raw: Option<String> = row.get(11)?;
        let form_type: Option<String> = row.get(12)?;
        Ok((|| {
            let document = doc_res?;
            let filing_date = filing_date_raw
                .map(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(invalid))
                .transpose()?;
            Ok(CachedSecFilingDocument {
                document,
                filing_date,
                form_type,
            })
        })())
    }

    pub fn count_sec_filings_by_asset(&self) -> Result<HashMap<AssetId, usize>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT asset_id, COUNT(*) FROM sec_filings GROUP BY asset_id")?;
        let rows = stmt.query_map([], |row| {
            let id_raw: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((id_raw, count))
        })?;

        let mut counts = HashMap::new();
        for row in rows {
            let (id_raw, count) = row?;
            let id = AssetId::from_str(&id_raw).map_err(invalid)?;
            counts.insert(id, usize::try_from(count).unwrap_or(0));
        }
        Ok(counts)
    }

    pub fn latest_sec_filing_date_by_asset(
        &self,
    ) -> Result<HashMap<AssetId, NaiveDate>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT asset_id, MAX(filing_date) FROM sec_filings GROUP BY asset_id")?;
        let rows = stmt.query_map([], |row| {
            let id_raw: String = row.get(0)?;
            let date_raw: Option<String> = row.get(1)?;
            Ok((id_raw, date_raw))
        })?;

        let mut out = HashMap::new();
        for row in rows {
            let (id_raw, date_raw) = row?;
            if let Some(d_str) = date_raw {
                let id = AssetId::from_str(&id_raw).map_err(invalid)?;
                let date = NaiveDate::parse_from_str(&d_str, "%Y-%m-%d").map_err(invalid)?;
                out.insert(id, date);
            }
        }
        Ok(out)
    }

    fn read_sec_filing_row(row: &Row<'_>) -> rusqlite::Result<Result<SecFiling, StorageError>> {
        let asset_raw: String = row.get(0)?;
        let accession_number: String = row.get(1)?;
        let form_type: String = row.get(2)?;
        let category_raw: String = row.get(3)?;
        let filing_date_raw: String = row.get(4)?;
        let report_date_raw: Option<String> = row.get(5)?;
        let primary_document: Option<String> = row.get(6)?;
        let description: Option<String> = row.get(7)?;
        let sec_url: String = row.get(8)?;
        let source: String = row.get(9)?;
        let items_json: String = row.get(10)?;

        Ok((|| {
            let asset_id = AssetId::from_str(&asset_raw).map_err(invalid)?;
            let category = FilingCategory::from_str(&category_raw).map_err(invalid)?;
            let filing_date =
                NaiveDate::parse_from_str(&filing_date_raw, "%Y-%m-%d").map_err(invalid)?;
            let report_date = report_date_raw
                .map(|raw| NaiveDate::parse_from_str(&raw, "%Y-%m-%d").map_err(invalid))
                .transpose()?;
            let items: Vec<String> = serde_json::from_str(&items_json).unwrap_or_default();
            Ok(SecFiling {
                asset_id,
                accession_number,
                form_type,
                category,
                filing_date,
                report_date,
                primary_document,
                description,
                sec_url,
                source,
                items,
            })
        })())
    }

    // ---- Biotech Financials (XBRL Cache + Pro-Forma Overrides) ----

    pub fn get_biotech_financials(
        &self,
        asset_id: AssetId,
    ) -> Result<Option<BiotechFinancials>, StorageError> {
        self.conn
            .query_row(
                "SELECT asset_id, reporting_currency, cash_and_equivalents, marketable_securities,
                        total_debt, quarterly_operating_burn, rd_expense_ttm, shares_outstanding,
                        shares_1y_ago, shares_3y_ago, period_end_date, xbrl_synced_at,
                        override_cash, override_debt, override_quarterly_burn, stated_runway_note,
                        shelf_atm_notes, override_updated_at
                 FROM biotech_financials
                 WHERE asset_id = ?1",
                params![asset_id.to_string()],
                Self::read_biotech_financials_row,
            )
            .optional()?
            .transpose()
    }

    pub fn upsert_biotech_financials(&self, fin: &BiotechFinancials) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO biotech_financials (
                asset_id, reporting_currency, cash_and_equivalents, marketable_securities,
                total_debt, quarterly_operating_burn, rd_expense_ttm, shares_outstanding,
                shares_1y_ago, shares_3y_ago, period_end_date, xbrl_synced_at,
                override_cash, override_debt, override_quarterly_burn, stated_runway_note,
                shelf_atm_notes, override_updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18
             )
             ON CONFLICT(asset_id) DO UPDATE SET
                reporting_currency = excluded.reporting_currency,
                cash_and_equivalents = excluded.cash_and_equivalents,
                marketable_securities = excluded.marketable_securities,
                total_debt = excluded.total_debt,
                quarterly_operating_burn = excluded.quarterly_operating_burn,
                rd_expense_ttm = excluded.rd_expense_ttm,
                shares_outstanding = excluded.shares_outstanding,
                shares_1y_ago = excluded.shares_1y_ago,
                shares_3y_ago = excluded.shares_3y_ago,
                period_end_date = excluded.period_end_date,
                xbrl_synced_at = excluded.xbrl_synced_at,
                override_cash = excluded.override_cash,
                override_debt = excluded.override_debt,
                override_quarterly_burn = excluded.override_quarterly_burn,
                stated_runway_note = excluded.stated_runway_note,
                shelf_atm_notes = excluded.shelf_atm_notes,
                override_updated_at = excluded.override_updated_at",
            params![
                fin.asset_id.to_string(),
                fin.reporting_currency,
                fin.cash_and_equivalents.map(|d| d.to_string()),
                fin.marketable_securities.map(|d| d.to_string()),
                fin.total_debt.map(|d| d.to_string()),
                fin.quarterly_operating_burn.map(|d| d.to_string()),
                fin.rd_expense_ttm.map(|d| d.to_string()),
                fin.shares_outstanding.map(|d| d.to_string()),
                fin.shares_1y_ago.map(|d| d.to_string()),
                fin.shares_3y_ago.map(|d| d.to_string()),
                fin.period_end_date
                    .map(|d| d.format("%Y-%m-%d").to_string()),
                fin.xbrl_synced_at.map(|ts| ts.to_rfc3339()),
                fin.override_cash.map(|d| d.to_string()),
                fin.override_debt.map(|d| d.to_string()),
                fin.override_quarterly_burn.map(|d| d.to_string()),
                fin.stated_runway_note,
                fin.shelf_atm_notes,
                fin.override_updated_at.map(|ts| ts.to_rfc3339()),
            ],
        )?;
        Ok(())
    }

    /// Updates cached XBRL columns while preserving any manual pro-forma
    /// overrides and notes previously saved by the user.
    pub fn merge_xbrl_financials(
        &self,
        asset_id: AssetId,
        snap: &XbrlFinancialsSnapshot,
        synced_at: DateTime<Utc>,
    ) -> Result<BiotechFinancials, StorageError> {
        let mut fin = self
            .get_biotech_financials(asset_id)?
            .unwrap_or_else(|| BiotechFinancials::empty(asset_id, &snap.reporting_currency));

        if !snap.reporting_currency.trim().is_empty() {
            fin.reporting_currency = snap.reporting_currency.trim().to_ascii_uppercase();
        }
        fin.cash_and_equivalents = snap.cash_and_equivalents;
        fin.marketable_securities = snap.marketable_securities;
        fin.total_debt = snap.total_debt;
        fin.quarterly_operating_burn = snap.quarterly_operating_burn;
        fin.rd_expense_ttm = snap.rd_expense_ttm;
        fin.shares_outstanding = snap.shares_outstanding;
        fin.shares_1y_ago = snap.shares_1y_ago;
        fin.shares_3y_ago = snap.shares_3y_ago;
        fin.period_end_date = snap.period_end_date;
        fin.xbrl_synced_at = Some(synced_at);

        self.upsert_biotech_financials(&fin)?;
        Ok(fin)
    }

    pub fn list_biotech_financials(&self) -> Result<Vec<BiotechFinancials>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, reporting_currency, cash_and_equivalents, marketable_securities,
                    total_debt, quarterly_operating_burn, rd_expense_ttm, shares_outstanding,
                    shares_1y_ago, shares_3y_ago, period_end_date, xbrl_synced_at,
                    override_cash, override_debt, override_quarterly_burn, stated_runway_note,
                    shelf_atm_notes, override_updated_at
             FROM biotech_financials",
        )?;
        let rows = stmt.query_map([], Self::read_biotech_financials_row)?;
        rows.map(|r| r?).collect()
    }

    fn read_biotech_financials_row(
        row: &Row<'_>,
    ) -> rusqlite::Result<Result<BiotechFinancials, StorageError>> {
        let asset_raw: String = row.get(0)?;
        let reporting_currency: String = row.get(1)?;
        let cash_raw: Option<String> = row.get(2)?;
        let mkt_raw: Option<String> = row.get(3)?;
        let debt_raw: Option<String> = row.get(4)?;
        let burn_raw: Option<String> = row.get(5)?;
        let rd_raw: Option<String> = row.get(6)?;
        let shares_raw: Option<String> = row.get(7)?;
        let shares_1y_raw: Option<String> = row.get(8)?;
        let shares_3y_raw: Option<String> = row.get(9)?;
        let period_end_raw: Option<String> = row.get(10)?;
        let xbrl_synced_raw: Option<String> = row.get(11)?;
        let override_cash_raw: Option<String> = row.get(12)?;
        let override_debt_raw: Option<String> = row.get(13)?;
        let override_burn_raw: Option<String> = row.get(14)?;
        let stated_runway_note: Option<String> = row.get(15)?;
        let shelf_atm_notes: Option<String> = row.get(16)?;
        let override_updated_raw: Option<String> = row.get(17)?;

        Ok((|| {
            let asset_id = AssetId::from_str(&asset_raw).map_err(invalid)?;
            let period_end_date = period_end_raw
                .map(|raw| NaiveDate::parse_from_str(&raw, "%Y-%m-%d").map_err(invalid))
                .transpose()?;
            let xbrl_synced_at = xbrl_synced_raw
                .map(|raw| {
                    DateTime::parse_from_rfc3339(&raw)
                        .map(|dt| dt.with_timezone(&Utc))
                        .map_err(invalid)
                })
                .transpose()?;
            let override_updated_at = override_updated_raw
                .map(|raw| {
                    DateTime::parse_from_rfc3339(&raw)
                        .map(|dt| dt.with_timezone(&Utc))
                        .map_err(invalid)
                })
                .transpose()?;

            Ok(BiotechFinancials {
                asset_id,
                reporting_currency,
                cash_and_equivalents: parse_optional_decimal(cash_raw)?,
                marketable_securities: parse_optional_decimal(mkt_raw)?,
                total_debt: parse_optional_decimal(debt_raw)?,
                quarterly_operating_burn: parse_optional_decimal(burn_raw)?,
                rd_expense_ttm: parse_optional_decimal(rd_raw)?,
                shares_outstanding: parse_optional_decimal(shares_raw)?,
                shares_1y_ago: parse_optional_decimal(shares_1y_raw)?,
                shares_3y_ago: parse_optional_decimal(shares_3y_raw)?,
                period_end_date,
                xbrl_synced_at,
                override_cash: parse_optional_decimal(override_cash_raw)?,
                override_debt: parse_optional_decimal(override_debt_raw)?,
                override_quarterly_burn: parse_optional_decimal(override_burn_raw)?,
                stated_runway_note,
                shelf_atm_notes,
                override_updated_at,
            })
        })())
    }

    // ---- Bulk Scope Helpers (for Biotech Matrix / Alerts) ----

    /// Returns the set of all asset IDs present in at least one watchlist.
    pub fn list_all_watchlisted_asset_ids(&self) -> Result<HashSet<AssetId>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT asset_id FROM watchlist_members")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut ids = HashSet::new();
        for row in rows {
            ids.insert(AssetId::from_str(&row?).map_err(invalid)?);
        }
        Ok(ids)
    }

    /// Returns the set of all asset IDs with a positive open quantity in at least
    /// one portfolio, replayed through the pure portfolio engine so splits/sells
    /// are exact.
    pub fn list_held_asset_ids(&self) -> Result<HashSet<AssetId>, StorageError> {
        let portfolios = self.list_portfolios()?;
        let mut held = HashSet::new();
        for p in portfolios {
            let txs = self.list_transactions(Some(p.id()), None)?;
            if txs.is_empty() {
                continue;
            }
            if let Ok(positions) = build_holdings(&txs) {
                for (asset_id, pos) in positions {
                    if pos.quantity() > Decimal::ZERO {
                        held.insert(asset_id);
                    }
                }
            }
        }
        Ok(held)
    }
}
