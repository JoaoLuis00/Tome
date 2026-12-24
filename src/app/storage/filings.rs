use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use rust_decimal::Decimal;

use super::{
    StorageError, Store, col_date, col_dt, col_opt_date, col_opt_dec, col_opt_dt, col_parse,
    fmt_opt_date,
};
use crate::domain::research::{
    AssetExternalId, BiotechFinancials, CachedSecFilingDocument, FilingCategory, SecFiling,
    SecFilingDocument, SecFilingDocumentMeta,
};
use crate::engine::portfolio_engine::build_holdings;
use crate::ids::AssetId;
use crate::research_data::XbrlFinancialsSnapshot;

const DOC_ORDER: &str = "CASE doc_role WHEN 'ex99_1' THEN 0 WHEN 'ex99_2' THEN 1 WHEN 'business_summary' THEN 2 WHEN 'primary' THEN 3 ELSE 4 END, doc_role ASC";
const DOC_JOIN_ORDER: &str = "COALESCE(f.filing_date, '') DESC, d.accession_number DESC, CASE d.doc_role WHEN 'ex99_1' THEN 0 WHEN 'ex99_2' THEN 1 WHEN 'business_summary' THEN 2 WHEN 'primary' THEN 3 ELSE 4 END, d.doc_role ASC";

impl Store {
    pub fn get_asset_external_id(
        &self,
        asset_id: AssetId,
        provider: &str,
    ) -> Result<Option<AssetExternalId>, StorageError> {
        self.query_opt(
            "SELECT asset_id, provider, external_id, metadata_json, synced_at FROM asset_external_ids WHERE asset_id = ?1 AND provider = ?2",
            params![asset_id.to_string(), provider],
            Self::read_external_id_row,
        )
    }

    pub fn upsert_asset_external_id(&self, ext: &AssetExternalId) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO asset_external_ids (asset_id, provider, external_id, metadata_json, synced_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(asset_id, provider) DO UPDATE SET external_id = excluded.external_id, metadata_json = excluded.metadata_json, synced_at = excluded.synced_at",
            params![ext.asset_id.to_string(), ext.provider, ext.external_id, ext.metadata_json, ext.synced_at.to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn delete_asset_external_id(
        &self,
        asset_id: AssetId,
        provider: &str,
    ) -> Result<bool, StorageError> {
        Ok(self.conn.execute(
            "DELETE FROM asset_external_ids WHERE asset_id = ?1 AND provider = ?2",
            params![asset_id.to_string(), provider],
        )? > 0)
    }

    pub fn list_asset_external_ids_by_provider(
        &self,
        provider: &str,
    ) -> Result<HashMap<AssetId, AssetExternalId>, StorageError> {
        let rows = self.query_all(
            "SELECT asset_id, provider, external_id, metadata_json, synced_at FROM asset_external_ids WHERE provider = ?1",
            params![provider],
            Self::read_external_id_row,
        )?;
        Ok(rows.into_iter().map(|e| (e.asset_id, e)).collect())
    }

    fn read_external_id_row(r: &Row<'_>) -> Result<AssetExternalId, StorageError> {
        Ok(AssetExternalId {
            asset_id: col_parse(r, 0)?,
            provider: r.get(1)?,
            external_id: r.get(2)?,
            metadata_json: r.get(3)?,
            synced_at: col_dt(r, 4)?,
        })
    }

    pub fn list_sec_filings(
        &self,
        asset_id: AssetId,
        category: Option<FilingCategory>,
        limit: Option<usize>,
    ) -> Result<Vec<SecFiling>, StorageError> {
        let lim = limit.unwrap_or(500).min(1000) as i64;
        const COLS: &str = "asset_id, accession_number, form_type, category, filing_date, report_date, primary_document, description, sec_url, source, items_json";
        match category {
            Some(cat) => self.query_all(
                &format!("SELECT {COLS} FROM sec_filings WHERE asset_id = ?1 AND category = ?2 ORDER BY filing_date DESC, accession_number DESC LIMIT ?3"),
                params![asset_id.to_string(), cat.as_str(), lim],
                Self::read_sec_filing_row,
            ),
            None => self.query_all(
                &format!("SELECT {COLS} FROM sec_filings WHERE asset_id = ?1 ORDER BY filing_date DESC, accession_number DESC LIMIT ?2"),
                params![asset_id.to_string(), lim],
                Self::read_sec_filing_row,
            ),
        }
    }

    pub fn list_all_sec_filings_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<SecFiling>>, StorageError> {
        self.query_grouped(
            "SELECT asset_id, accession_number, form_type, category, filing_date, report_date, primary_document, description, sec_url, source, items_json
             FROM sec_filings ORDER BY filing_date DESC, accession_number DESC",
            [],
            Self::read_sec_filing_row,
            |f| f.asset_id,
        )
    }

    pub fn upsert_sec_filings_batch(&self, filings: &[SecFiling]) -> Result<usize, StorageError> {
        if filings.is_empty() {
            return Ok(0);
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut check =
            tx.prepare("SELECT 1 FROM sec_filings WHERE asset_id = ?1 AND accession_number = ?2")?;
        let mut upsert = tx.prepare(
            "INSERT INTO sec_filings (asset_id, accession_number, form_type, category, filing_date,
                report_date, primary_document, description, sec_url, source, items_json)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(asset_id, accession_number) DO UPDATE SET
                form_type = excluded.form_type, category = excluded.category, filing_date = excluded.filing_date,
                report_date = excluded.report_date, primary_document = excluded.primary_document,
                description = excluded.description, sec_url = excluded.sec_url, source = excluded.source, items_json = excluded.items_json",
        )?;
        let mut inserted = 0;
        for f in filings {
            let aid = f.asset_id.to_string();
            if check
                .query_row(params![&aid, &f.accession_number], |r| r.get::<_, i64>(0))
                .optional()?
                .is_none()
            {
                inserted += 1;
            }
            let items_json = serde_json::to_string(&f.items).unwrap_or_else(|_| "[]".into());
            upsert.execute(params![
                aid,
                f.accession_number,
                f.form_type,
                f.category.as_str(),
                f.filing_date.format("%Y-%m-%d").to_string(),
                fmt_opt_date(f.report_date),
                f.primary_document,
                f.description,
                f.sec_url,
                f.source,
                items_json,
            ])?;
        }
        drop((check, upsert));
        tx.commit()?;
        Ok(inserted)
    }

    pub fn delete_sec_filings_for_asset(&self, asset_id: AssetId) -> Result<usize, StorageError> {
        let aid = asset_id.to_string();
        self.conn.execute(
            "DELETE FROM sec_filing_documents WHERE asset_id = ?1",
            params![&aid],
        )?;
        Ok(self
            .conn
            .execute("DELETE FROM sec_filings WHERE asset_id = ?1", params![aid])?)
    }

    pub fn get_sec_filing_by_accession(
        &self,
        asset_id: AssetId,
        accession_number: &str,
    ) -> Result<Option<SecFiling>, StorageError> {
        self.query_opt(
            "SELECT asset_id, accession_number, form_type, category, filing_date, report_date, primary_document, description, sec_url, source, items_json
             FROM sec_filings WHERE asset_id = ?1 AND accession_number = ?2",
            params![asset_id.to_string(), accession_number.trim()],
            Self::read_sec_filing_row,
        )
    }

    pub fn upsert_sec_filing_documents_batch(
        &self,
        docs: &[SecFilingDocument],
    ) -> Result<usize, StorageError> {
        if docs.is_empty() {
            return Ok(0);
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut check = tx.prepare("SELECT 1 FROM sec_filing_documents WHERE asset_id = ?1 AND accession_number = ?2 AND doc_role = ?3")?;
        let mut upsert = tx.prepare(
            "INSERT INTO sec_filing_documents (asset_id, accession_number, doc_role, doc_type, filename,
                description, sec_url, plain_text, char_count, excerpt, fetched_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(asset_id, accession_number, doc_role) DO UPDATE SET
                doc_type = excluded.doc_type, filename = excluded.filename, description = excluded.description,
                sec_url = excluded.sec_url, plain_text = excluded.plain_text, char_count = excluded.char_count,
                excerpt = excluded.excerpt, fetched_at = excluded.fetched_at",
        )?;
        let mut inserted = 0;
        for d in docs {
            let aid = d.asset_id.to_string();
            if check
                .query_row(params![&aid, &d.accession_number, &d.doc_role], |r| {
                    r.get::<_, i64>(0)
                })
                .optional()?
                .is_none()
            {
                inserted += 1;
            }
            upsert.execute(params![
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
        drop((check, upsert));
        tx.commit()?;
        Ok(inserted)
    }

    pub fn list_sec_filing_document_metas(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<SecFilingDocumentMeta>, StorageError> {
        self.query_all(
            "SELECT d.asset_id, d.accession_number, d.doc_role, d.doc_type, d.filename,
                    d.description, d.sec_url, d.char_count, d.excerpt, d.fetched_at, f.filing_date, f.form_type
             FROM sec_filing_documents d LEFT JOIN sec_filings f ON f.asset_id = d.asset_id AND f.accession_number = d.accession_number
             WHERE d.asset_id = ?1 ORDER BY COALESCE(f.filing_date, '') DESC, d.accession_number DESC, d.doc_role ASC",
            params![asset_id.to_string()],
            Self::read_sec_filing_document_meta_row,
        )
    }

    pub fn list_sec_filing_documents_for_accession(
        &self,
        asset_id: AssetId,
        accession_number: &str,
    ) -> Result<Vec<SecFilingDocument>, StorageError> {
        let sql = format!(
            "SELECT asset_id, accession_number, doc_role, doc_type, filename, description, sec_url, plain_text, char_count, excerpt, fetched_at
             FROM sec_filing_documents WHERE asset_id = ?1 AND accession_number = ?2 ORDER BY {DOC_ORDER}"
        );
        self.query_all(
            &sql,
            params![asset_id.to_string(), accession_number.trim()],
            Self::read_sec_filing_document_row,
        )
    }

    pub fn list_sec_filing_documents_for_asset(
        &self,
        asset_id: AssetId,
        limit: Option<usize>,
    ) -> Result<Vec<SecFilingDocument>, StorageError> {
        let lim = limit.unwrap_or(200).min(1000) as i64;
        let sql = format!(
            "SELECT d.asset_id, d.accession_number, d.doc_role, d.doc_type, d.filename,
                    d.description, d.sec_url, d.plain_text, d.char_count, d.excerpt, d.fetched_at
             FROM sec_filing_documents d LEFT JOIN sec_filings f ON f.asset_id = d.asset_id AND f.accession_number = d.accession_number
             WHERE d.asset_id = ?1 ORDER BY {DOC_JOIN_ORDER} LIMIT ?2"
        );
        self.query_all(
            &sql,
            params![asset_id.to_string(), lim],
            Self::read_sec_filing_document_row,
        )
    }

    pub fn list_cached_sec_filing_documents(
        &self,
        asset_id: AssetId,
        limit: Option<usize>,
    ) -> Result<Vec<CachedSecFilingDocument>, StorageError> {
        let lim = limit.unwrap_or(50).min(500) as i64;
        let sql = format!(
            "SELECT d.asset_id, d.accession_number, d.doc_role, d.doc_type, d.filename,
                    d.description, d.sec_url, d.plain_text, d.char_count, d.excerpt, d.fetched_at, f.filing_date, f.form_type
             FROM sec_filing_documents d LEFT JOIN sec_filings f ON f.asset_id = d.asset_id AND f.accession_number = d.accession_number
             WHERE d.asset_id = ?1 ORDER BY {DOC_JOIN_ORDER} LIMIT ?2"
        );
        self.query_all(
            &sql,
            params![asset_id.to_string(), lim],
            Self::read_cached_sec_filing_document_row,
        )
    }

    pub fn list_all_cached_sec_filing_documents_grouped(
        &self,
    ) -> Result<HashMap<AssetId, Vec<CachedSecFilingDocument>>, StorageError> {
        self.query_grouped(
            "SELECT d.asset_id, d.accession_number, d.doc_role, d.doc_type, d.filename,
                    d.description, d.sec_url, d.plain_text, d.char_count, d.excerpt, d.fetched_at, f.filing_date, f.form_type
             FROM sec_filing_documents d LEFT JOIN sec_filings f ON f.asset_id = d.asset_id AND f.accession_number = d.accession_number
             ORDER BY d.asset_id ASC, COALESCE(f.filing_date, '') DESC, d.accession_number DESC",
            [],
            Self::read_cached_sec_filing_document_row,
            |d| d.document.asset_id,
        )
    }

    pub fn cached_sec_document_accessions(
        &self,
        asset_id: AssetId,
    ) -> Result<HashSet<String>, StorageError> {
        let rows = self.query_all(
            "SELECT DISTINCT accession_number FROM sec_filing_documents WHERE asset_id = ?1",
            params![asset_id.to_string()],
            |r| Ok(r.get::<_, String>(0)?),
        )?;
        Ok(rows.into_iter().collect())
    }

    fn read_sec_filing_document_meta_row(
        r: &Row<'_>,
    ) -> Result<SecFilingDocumentMeta, StorageError> {
        Ok(SecFilingDocumentMeta {
            asset_id: col_parse(r, 0)?,
            accession_number: r.get(1)?,
            doc_role: r.get(2)?,
            doc_type: r.get(3)?,
            filename: r.get(4)?,
            description: r.get(5)?,
            sec_url: r.get(6)?,
            char_count: usize::try_from(r.get::<_, i64>(7)?.max(0)).unwrap_or(0),
            excerpt: r.get(8)?,
            fetched_at: col_dt(r, 9)?,
            filing_date: col_opt_date(r, 10)?,
            form_type: r.get(11)?,
        })
    }

    fn read_sec_filing_document_row(r: &Row<'_>) -> Result<SecFilingDocument, StorageError> {
        Ok(SecFilingDocument {
            asset_id: col_parse(r, 0)?,
            accession_number: r.get(1)?,
            doc_role: r.get(2)?,
            doc_type: r.get(3)?,
            filename: r.get(4)?,
            description: r.get(5)?,
            sec_url: r.get(6)?,
            plain_text: r.get(7)?,
            char_count: usize::try_from(r.get::<_, i64>(8)?.max(0)).unwrap_or(0),
            excerpt: r.get(9)?,
            fetched_at: col_dt(r, 10)?,
        })
    }

    fn read_cached_sec_filing_document_row(
        r: &Row<'_>,
    ) -> Result<CachedSecFilingDocument, StorageError> {
        Ok(CachedSecFilingDocument {
            document: Self::read_sec_filing_document_row(r)?,
            filing_date: col_opt_date(r, 11)?,
            form_type: r.get(12)?,
        })
    }

    pub fn count_sec_filings_by_asset(&self) -> Result<HashMap<AssetId, usize>, StorageError> {
        let rows = self.query_all(
            "SELECT asset_id, COUNT(*) FROM sec_filings GROUP BY asset_id",
            [],
            |r| {
                Ok((
                    col_parse::<AssetId>(r, 0)?,
                    usize::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                ))
            },
        )?;
        Ok(rows.into_iter().collect())
    }

    pub fn latest_sec_filing_date_by_asset(
        &self,
    ) -> Result<HashMap<AssetId, NaiveDate>, StorageError> {
        let rows = self.query_all(
            "SELECT asset_id, MAX(filing_date) FROM sec_filings GROUP BY asset_id",
            [],
            |r| Ok((col_parse::<AssetId>(r, 0)?, col_opt_date(r, 1)?)),
        )?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, d)| d.map(|dt| (id, dt)))
            .collect())
    }

    fn read_sec_filing_row(r: &Row<'_>) -> Result<SecFiling, StorageError> {
        let items_json: String = r.get(10)?;
        Ok(SecFiling {
            asset_id: col_parse(r, 0)?,
            accession_number: r.get(1)?,
            form_type: r.get(2)?,
            category: col_parse(r, 3)?,
            filing_date: col_date(r, 4)?,
            report_date: col_opt_date(r, 5)?,
            primary_document: r.get(6)?,
            description: r.get(7)?,
            sec_url: r.get(8)?,
            source: r.get(9)?,
            items: serde_json::from_str(&items_json).unwrap_or_default(),
        })
    }

    pub fn get_biotech_financials(
        &self,
        asset_id: AssetId,
    ) -> Result<Option<BiotechFinancials>, StorageError> {
        self.query_opt(
            "SELECT asset_id, reporting_currency, cash_and_equivalents, marketable_securities, total_debt,
                    quarterly_operating_burn, rd_expense_ttm, shares_outstanding, shares_1y_ago, shares_3y_ago,
                    period_end_date, xbrl_synced_at, override_cash, override_debt, override_quarterly_burn,
                    stated_runway_note, shelf_atm_notes, override_updated_at
             FROM biotech_financials WHERE asset_id = ?1",
            params![asset_id.to_string()],
            Self::read_biotech_financials_row,
        )
    }

    pub fn upsert_biotech_financials(&self, fin: &BiotechFinancials) -> Result<(), StorageError> {
        let opt_s = |d: Option<Decimal>| d.map(|v| v.to_string());
        self.conn.execute(
            "INSERT INTO biotech_financials (
                asset_id, reporting_currency, cash_and_equivalents, marketable_securities,
                total_debt, quarterly_operating_burn, rd_expense_ttm, shares_outstanding,
                shares_1y_ago, shares_3y_ago, period_end_date, xbrl_synced_at,
                override_cash, override_debt, override_quarterly_burn, stated_runway_note,
                shelf_atm_notes, override_updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
             ON CONFLICT(asset_id) DO UPDATE SET
                reporting_currency = excluded.reporting_currency, cash_and_equivalents = excluded.cash_and_equivalents,
                marketable_securities = excluded.marketable_securities, total_debt = excluded.total_debt,
                quarterly_operating_burn = excluded.quarterly_operating_burn, rd_expense_ttm = excluded.rd_expense_ttm,
                shares_outstanding = excluded.shares_outstanding, shares_1y_ago = excluded.shares_1y_ago,
                shares_3y_ago = excluded.shares_3y_ago, period_end_date = excluded.period_end_date,
                xbrl_synced_at = excluded.xbrl_synced_at, override_cash = excluded.override_cash,
                override_debt = excluded.override_debt, override_quarterly_burn = excluded.override_quarterly_burn,
                stated_runway_note = excluded.stated_runway_note, shelf_atm_notes = excluded.shelf_atm_notes,
                override_updated_at = excluded.override_updated_at",
            params![
                fin.asset_id.to_string(), fin.reporting_currency, opt_s(fin.cash_and_equivalents),
                opt_s(fin.marketable_securities), opt_s(fin.total_debt), opt_s(fin.quarterly_operating_burn),
                opt_s(fin.rd_expense_ttm), opt_s(fin.shares_outstanding), opt_s(fin.shares_1y_ago),
                opt_s(fin.shares_3y_ago), fmt_opt_date(fin.period_end_date), fin.xbrl_synced_at.map(|ts| ts.to_rfc3339()),
                opt_s(fin.override_cash), opt_s(fin.override_debt), opt_s(fin.override_quarterly_burn),
                fin.stated_runway_note, fin.shelf_atm_notes, fin.override_updated_at.map(|ts| ts.to_rfc3339()),
            ],
        )?;
        Ok(())
    }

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
        self.query_all(
            "SELECT asset_id, reporting_currency, cash_and_equivalents, marketable_securities, total_debt,
                    quarterly_operating_burn, rd_expense_ttm, shares_outstanding, shares_1y_ago, shares_3y_ago,
                    period_end_date, xbrl_synced_at, override_cash, override_debt, override_quarterly_burn,
                    stated_runway_note, shelf_atm_notes, override_updated_at
             FROM biotech_financials",
            [],
            Self::read_biotech_financials_row,
        )
    }

    fn read_biotech_financials_row(r: &Row<'_>) -> Result<BiotechFinancials, StorageError> {
        Ok(BiotechFinancials {
            asset_id: col_parse(r, 0)?,
            reporting_currency: r.get(1)?,
            cash_and_equivalents: col_opt_dec(r, 2)?,
            marketable_securities: col_opt_dec(r, 3)?,
            total_debt: col_opt_dec(r, 4)?,
            quarterly_operating_burn: col_opt_dec(r, 5)?,
            rd_expense_ttm: col_opt_dec(r, 6)?,
            shares_outstanding: col_opt_dec(r, 7)?,
            shares_1y_ago: col_opt_dec(r, 8)?,
            shares_3y_ago: col_opt_dec(r, 9)?,
            period_end_date: col_opt_date(r, 10)?,
            xbrl_synced_at: col_opt_dt(r, 11)?,
            override_cash: col_opt_dec(r, 12)?,
            override_debt: col_opt_dec(r, 13)?,
            override_quarterly_burn: col_opt_dec(r, 14)?,
            stated_runway_note: r.get(15)?,
            shelf_atm_notes: r.get(16)?,
            override_updated_at: col_opt_dt(r, 17)?,
        })
    }

    pub fn list_all_watchlisted_asset_ids(&self) -> Result<HashSet<AssetId>, StorageError> {
        Ok(self
            .query_all("SELECT DISTINCT asset_id FROM watchlist_members", [], |r| {
                col_parse(r, 0)
            })?
            .into_iter()
            .collect())
    }

    pub fn list_held_asset_ids(&self) -> Result<HashSet<AssetId>, StorageError> {
        let mut held = HashSet::new();
        for p in self.list_portfolios()? {
            let txs = self.list_transactions(Some(p.id()), None)?;
            if !txs.is_empty()
                && let Ok(positions) = build_holdings(&txs)
            {
                held.extend(
                    positions
                        .into_iter()
                        .filter(|(_, pos)| pos.quantity() > Decimal::ZERO)
                        .map(|(id, _)| id),
                );
            }
        }
        Ok(held)
    }
}
