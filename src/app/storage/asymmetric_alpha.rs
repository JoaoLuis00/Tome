use chrono::{DateTime, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::domain::captable_forensics::CapTableForensicsInput;
use crate::domain::shockwave_arbitrage::{ShelfProvenanceInput, ShockwaveEventInput};
use crate::domain::silent_conviction::SilentConvictionInput;

use super::{StorageError, Store, col_dt, col_json, to_json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSilentConviction {
    pub program_id: String,
    pub input: SilentConvictionInput,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredCapTableForensics {
    pub ticker: String,
    pub input: CapTableForensicsInput,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredShockwaveScan {
    pub id: String,
    pub label: String,
    pub input: ShockwaveEventInput,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredShelfProvenance {
    pub program_id: String,
    pub input: ShelfProvenanceInput,
    pub updated_at: DateTime<Utc>,
}

fn normalize_ticker(ticker: &str) -> String {
    ticker.trim().to_ascii_uppercase()
}

impl Store {
    pub fn upsert_program_silent_conviction(
        &self,
        program_id: &str,
        input: &SilentConvictionInput,
    ) -> Result<StoredSilentConviction, StorageError> {
        let updated_at = self.upsert_json_doc(
            "program_silent_conviction",
            "program_id",
            program_id,
            "input_json",
            "updated_at",
            input,
        )?;
        Ok(StoredSilentConviction {
            program_id: program_id.into(),
            input: input.clone(),
            updated_at,
        })
    }

    pub fn get_program_silent_conviction(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredSilentConviction>, StorageError> {
        Ok(self
            .get_json_doc(
                "program_silent_conviction",
                "program_id",
                program_id,
                "input_json",
                "updated_at",
            )?
            .map(|(input, updated_at)| StoredSilentConviction {
                program_id: program_id.into(),
                input,
                updated_at,
            }))
    }

    pub fn delete_program_silent_conviction(&self, program_id: &str) -> Result<bool, StorageError> {
        self.delete_by_key("program_silent_conviction", "program_id", program_id)
    }

    pub fn upsert_company_captable_forensics(
        &self,
        ticker: &str,
        input: &CapTableForensicsInput,
    ) -> Result<StoredCapTableForensics, StorageError> {
        let t = normalize_ticker(ticker);
        let updated_at = self.upsert_json_doc(
            "company_captable_forensics",
            "ticker",
            &t,
            "input_json",
            "updated_at",
            input,
        )?;
        Ok(StoredCapTableForensics {
            ticker: t,
            input: input.clone(),
            updated_at,
        })
    }

    pub fn get_company_captable_forensics(
        &self,
        ticker: &str,
    ) -> Result<Option<StoredCapTableForensics>, StorageError> {
        let t = normalize_ticker(ticker);
        Ok(self
            .get_json_doc(
                "company_captable_forensics",
                "ticker",
                &t,
                "input_json",
                "updated_at",
            )?
            .map(|(input, updated_at)| StoredCapTableForensics {
                ticker: t,
                input,
                updated_at,
            }))
    }

    pub fn delete_company_captable_forensics(&self, ticker: &str) -> Result<bool, StorageError> {
        self.delete_by_key(
            "company_captable_forensics",
            "ticker",
            &normalize_ticker(ticker),
        )
    }

    pub fn upsert_shockwave_event_scan(
        &self,
        id: &str,
        label: &str,
        input: &ShockwaveEventInput,
    ) -> Result<StoredShockwaveScan, StorageError> {
        let now = Utc::now();
        self.conn.execute(
            "INSERT INTO shockwave_event_scans (id, label, input_json, updated_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(id) DO UPDATE SET label = excluded.label, input_json = excluded.input_json, updated_at = excluded.updated_at",
            params![id, label, to_json(input)?, now.to_rfc3339()],
        )?;
        Ok(StoredShockwaveScan {
            id: id.into(),
            label: label.into(),
            input: input.clone(),
            updated_at: now,
        })
    }

    pub fn get_shockwave_event_scan(
        &self,
        id: &str,
    ) -> Result<Option<StoredShockwaveScan>, StorageError> {
        self.query_opt(
            "SELECT id, label, input_json, updated_at FROM shockwave_event_scans WHERE id = ?1",
            params![id],
            |r| {
                Ok(StoredShockwaveScan {
                    id: r.get(0)?,
                    label: r.get(1)?,
                    input: col_json(r, 2)?,
                    updated_at: col_dt(r, 3)?,
                })
            },
        )
    }

    pub fn list_shockwave_event_scans(&self) -> Result<Vec<StoredShockwaveScan>, StorageError> {
        self.query_all(
            "SELECT id, label, input_json, updated_at FROM shockwave_event_scans ORDER BY updated_at DESC, id ASC",
            [],
            |r| Ok(StoredShockwaveScan { id: r.get(0)?, label: r.get(1)?, input: col_json(r, 2)?, updated_at: col_dt(r, 3)? }),
        )
    }

    pub fn delete_shockwave_event_scan(&self, id: &str) -> Result<bool, StorageError> {
        self.delete_by_key("shockwave_event_scans", "id", id)
    }

    pub fn upsert_program_shelf_provenance(
        &self,
        program_id: &str,
        input: &ShelfProvenanceInput,
    ) -> Result<StoredShelfProvenance, StorageError> {
        let updated_at = self.upsert_json_doc(
            "program_shelf_provenance",
            "program_id",
            program_id,
            "input_json",
            "updated_at",
            input,
        )?;
        Ok(StoredShelfProvenance {
            program_id: program_id.into(),
            input: input.clone(),
            updated_at,
        })
    }

    pub fn get_program_shelf_provenance(
        &self,
        program_id: &str,
    ) -> Result<Option<StoredShelfProvenance>, StorageError> {
        Ok(self
            .get_json_doc(
                "program_shelf_provenance",
                "program_id",
                program_id,
                "input_json",
                "updated_at",
            )?
            .map(|(input, updated_at)| StoredShelfProvenance {
                program_id: program_id.into(),
                input,
                updated_at,
            }))
    }

    pub fn delete_program_shelf_provenance(&self, program_id: &str) -> Result<bool, StorageError> {
        self.delete_by_key("program_shelf_provenance", "program_id", program_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::captable_forensics::CapTableForensicsInput;
    use crate::domain::research::{DrugModality, ProgramStage};
    use crate::domain::shockwave_arbitrage::{
        DeliveryPkProfile, ReadoutOutcome, ShelfProvenanceInput, ShockwaveEventInput,
        ShockwavePeerInput, TargetPathwayOverlap,
    };
    use crate::domain::silent_conviction::SilentConvictionInput;
    use chrono::NaiveDate;
    use rust_decimal::dec;

    #[test]
    fn asymmetric_alpha_migration_v20_and_crud_roundtrip() {
        let store = Store::open_in_memory().unwrap();
        let version: i64 = store
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(
            version >= 20,
            "expected schema version >= 20, got {version}"
        );

        let pid = "prog-9c-1";
        assert!(store.get_program_silent_conviction(pid).unwrap().is_none());
        let sc = SilentConvictionInput {
            program_name: "ALPH-101".into(),
            sponsor_name: "Alpha Bio".into(),
            as_of_date: NaiveDate::from_ymd_opt(2026, 6, 1).unwrap(),
            pivotal_readout_date: Some(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap()),
            trials: vec![],
            trial_deltas: vec![],
            academic_works: vec![],
            job_postings: vec![],
            patents: vec![],
        };
        store.upsert_program_silent_conviction(pid, &sc).unwrap();
        let l_sc = store.get_program_silent_conviction(pid).unwrap().unwrap();
        assert_eq!((l_sc.program_id.as_str(), &l_sc.input), (pid, &sc));
        assert!(
            store.delete_program_silent_conviction(pid).unwrap()
                && !store.delete_program_silent_conviction(pid).unwrap()
        );
        assert!(store.get_program_silent_conviction(pid).unwrap().is_none());

        assert!(
            store
                .get_company_captable_forensics("bioc")
                .unwrap()
                .is_none()
        );
        let cap = CapTableForensicsInput {
            ticker: "BIOC".into(),
            basic_shares_outstanding: dec!(50_000_000),
            holdings: vec![],
            financings: vec![],
            insider_buys: vec![],
            cic_8k_events: vec![],
        };
        store
            .upsert_company_captable_forensics(" bioc ", &cap)
            .unwrap();
        let l_cap = store
            .get_company_captable_forensics("BIOC")
            .unwrap()
            .unwrap();
        assert_eq!((l_cap.ticker.as_str(), &l_cap.input), ("BIOC", &cap));
        assert!(
            store.delete_company_captable_forensics("bioc").unwrap()
                && store
                    .get_company_captable_forensics("BIOC")
                    .unwrap()
                    .is_none()
        );

        assert!(store.list_shockwave_event_scans().unwrap().is_empty());
        let sw = ShockwaveEventInput {
            event_ticker: "FAIL".into(),
            event_program: "FAIL-1".into(),
            target: "TYK2".into(),
            pathway: "JAK-STAT".into(),
            indication: "Psoriasis".into(),
            outcome: ReadoutOutcome::OffTargetSafetyBlowup,
            event_modality: DrugModality::SmallMolecule,
            event_delivery_pk: DeliveryPkProfile::OralSystemic,
            event_selectivity_ratio: Some(dec!(5)),
            failure_mechanism_notes: Some("JAK2 off-target cytopenia".into()),
            peers: vec![ShockwavePeerInput {
                ticker: "PEER".into(),
                company_name: "Peer Therapeutics".into(),
                program_name: "PEER-2".into(),
                target: "TYK2".into(),
                pathway: "JAK-STAT".into(),
                indication: "Psoriasis".into(),
                modality: DrugModality::SmallMolecule,
                delivery_pk: DeliveryPkProfile::OralSystemic,
                target_overlap: TargetPathwayOverlap::SameTargetDistinctBinding,
                stock_drawdown_pct: dec!(-25),
                selectivity_ratio: Some(dec!(500)),
                differentiation_notes: vec!["Allosteric JH2 binder".into()],
            }],
        };
        store
            .upsert_shockwave_event_scan("scan-1", "TYK2 Safety Shockwave", &sw)
            .unwrap();
        store
            .upsert_shockwave_event_scan("scan-2", "TYK2 Update", &sw)
            .unwrap();
        let f_sw = store.get_shockwave_event_scan("scan-1").unwrap().unwrap();
        assert_eq!(
            (
                f_sw.label.as_str(),
                &f_sw.input,
                store.list_shockwave_event_scans().unwrap().len()
            ),
            ("TYK2 Safety Shockwave", &sw, 2)
        );
        assert!(
            store.delete_shockwave_event_scan("scan-1").unwrap()
                && !store.delete_shockwave_event_scan("scan-1").unwrap()
        );
        assert_eq!(store.list_shockwave_event_scans().unwrap().len(), 1);

        assert!(store.get_program_shelf_provenance(pid).unwrap().is_none());
        let shelf = ShelfProvenanceInput {
            current_ticker: "NEWT".into(),
            current_sponsor: "NewCo Bio".into(),
            program_name: "NEWT-400".into(),
            inchikey: Some("BSYNRYMUTXBXSQ-UHFFFAOYSA-N".into()),
            synonyms: vec!["PF-06821497".into()],
            prior_trials: vec![],
            patent_transfers: vec![],
            current_stage: ProgramStage::Phase2,
            highest_derisked_phase_at_shelving: Some(ProgramStage::Phase2),
            shelving_notes: vec!["Strategic reprioritization after merger".into()],
            is_focused_biotech_acquirer: true,
            upfront_deal_value_usd_m: Some(dec!(25)),
        };
        store.upsert_program_shelf_provenance(pid, &shelf).unwrap();
        let l_sh = store.get_program_shelf_provenance(pid).unwrap().unwrap();
        assert_eq!((l_sh.program_id.as_str(), &l_sh.input), (pid, &shelf));
        assert!(
            store.delete_program_shelf_provenance(pid).unwrap()
                && store.get_program_shelf_provenance(pid).unwrap().is_none()
        );
    }
}
