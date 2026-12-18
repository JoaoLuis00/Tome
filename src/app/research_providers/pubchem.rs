//! Zero-key PubChem PUG-REST provider for small-molecule physicochemical
//! properties (MW, XLogP, TPSA, HBD, HBA, CanonicalSMILES, InChIKey) with
//! deterministic CNS MPO and BBB permeability heuristic scoring.

use serde_json::Value;

use super::http::{
    ThrottledClient, json_decimal as parse_decimal_field, json_str as parse_nonempty_str,
    json_u32 as parse_u32_field,
};
use crate::domain::translational_forensics::PubChemCompoundProperties;
use crate::engine::translational_forensics::compute_cns_mpo_and_bbb;
use crate::research_data::ResearchDataError;

const PUBCHEM_BASE_URL: &str = "https://pubchem.ncbi.nlm.nih.gov/rest/pug";
const USER_AGENT: &str = "Tome/0.1 (Personal Investment Platform; PubChem PUG-REST Client)";
const PROPERTY_FIELDS: &str =
    "MolecularWeight,XLogP,TPSA,HBondDonorCount,HBondAcceptorCount,CanonicalSMILES,InChIKey";

/// Rate-limited zero-key PubChem PUG-REST client.
pub struct PubChemProvider {
    http: ThrottledClient,
    base_url: String,
}

impl Default for PubChemProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl PubChemProvider {
    pub fn new() -> Self {
        Self {
            http: ThrottledClient::new("pubchem", USER_AGENT, 20, 250),
            base_url: PUBCHEM_BASE_URL.to_string(),
        }
    }

    pub fn provider_key(&self) -> &'static str {
        "pubchem_pug_rest"
    }

    /// Fetch physicochemical properties for a compound by generic/brand name
    /// from PubChem PUG-REST and attach CNS MPO / BBB permeability estimates.
    pub async fn fetch_compound_properties_by_name(
        &self,
        compound_name: &str,
    ) -> Result<Option<PubChemCompoundProperties>, ResearchDataError> {
        let trimmed = compound_name.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }

        let encoded_name: String = url::form_urlencoded::byte_serialize(trimmed.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        let url = format!(
            "{}/compound/name/{}/property/{}/JSON",
            self.base_url, encoded_name, PROPERTY_FIELDS
        );

        let Some(json) = self.http.get_json_allow_404(&url).await? else {
            return Ok(None);
        };
        Ok(parse_pubchem_properties(trimmed, &json))
    }
}

/// Parse a PubChem PUG-REST `PropertyTable` JSON payload into [`PubChemCompoundProperties`]
/// and compute deterministic CNS MPO score, BBB permeability tier, and estimated `Kp,uu`.
pub fn parse_pubchem_properties(
    query_name: &str,
    val: &Value,
) -> Option<PubChemCompoundProperties> {
    let props = val
        .get("PropertyTable")?
        .get("Properties")?
        .as_array()?
        .first()?;

    let cid = props.get("CID")?.as_u64()?;
    let molecular_weight_da = parse_decimal_field(props, "MolecularWeight").map(|d| d.round_dp(2));
    let xlogp = parse_decimal_field(props, "XLogP").map(|d| d.round_dp(2));
    let tpsa = parse_decimal_field(props, "TPSA").map(|d| d.round_dp(2));
    let hbond_donor_count = parse_u32_field(props, "HBondDonorCount");
    let hbond_acceptor_count = parse_u32_field(props, "HBondAcceptorCount");
    let canonical_smiles = parse_nonempty_str(props, "CanonicalSMILES")
        .or_else(|| parse_nonempty_str(props, "ConnectivitySMILES"))
        .or_else(|| parse_nonempty_str(props, "SMILES"));
    let inchikey = parse_nonempty_str(props, "InChIKey");

    let (cns_mpo_score, bbb_permeability_tier, estimated_kpuu) = compute_cns_mpo_and_bbb(
        molecular_weight_da,
        xlogp,
        tpsa,
        hbond_donor_count,
        hbond_acceptor_count,
    );

    Some(PubChemCompoundProperties {
        cid,
        query_name: query_name.trim().to_string(),
        molecular_weight_da,
        xlogp,
        tpsa,
        hbond_donor_count,
        hbond_acceptor_count,
        canonical_smiles,
        inchikey,
        cns_mpo_score,
        bbb_permeability_tier,
        estimated_kpuu,
    })
}

#[cfg(test)]
mod tests {
    use rust_decimal::dec;
    use serde_json::json;

    use super::*;
    use crate::domain::translational_forensics::CnsPermeabilityTier;

    #[test]
    fn parses_cns_penetrant_pubchem_fixture_with_high_mpo() {
        // Offline PUG-REST fixture resembling a CNS-penetrant small molecule (e.g. lorlatinib-like / donepezil-like).
        let fixture = json!({
            "PropertyTable": {
                "Properties": [
                    {
                        "CID": 71731823,
                        "MolecularWeight": "355.4",
                        "XLogP": 2.4,
                        "TPSA": 68.5,
                        "HBondDonorCount": 1,
                        "HBondAcceptorCount": 4,
                        "CanonicalSMILES": "CC1OC2=CC=CC=C2C1N",
                        "InChIKey": "IIBYAHWJQTYFKB-UHFFFAOYSA-N"
                    }
                ]
            }
        });

        let parsed = parse_pubchem_properties("cns_lead", &fixture).expect("parsed properties");
        assert_eq!(parsed.cid, 71731823);
        assert_eq!(parsed.query_name, "cns_lead");
        assert_eq!(parsed.molecular_weight_da, Some(dec!(355.40)));
        assert_eq!(parsed.xlogp, Some(dec!(2.40)));
        assert_eq!(parsed.tpsa, Some(dec!(68.50)));
        assert_eq!(parsed.hbond_donor_count, Some(1));
        assert_eq!(parsed.hbond_acceptor_count, Some(4));
        assert_eq!(
            parsed.canonical_smiles.as_deref(),
            Some("CC1OC2=CC=CC=C2C1N")
        );
        assert_eq!(
            parsed.inchikey.as_deref(),
            Some("IIBYAHWJQTYFKB-UHFFFAOYSA-N")
        );
        assert!(parsed.cns_mpo_score.unwrap() >= dec!(5.00));
        assert_eq!(parsed.bbb_permeability_tier, CnsPermeabilityTier::High);
        assert_eq!(parsed.estimated_kpuu, dec!(0.50));
    }

    #[test]
    fn parses_peripheral_polar_pubchem_fixture_with_low_bbb_permeability() {
        let fixture = json!({
            "PropertyTable": {
                "Properties": [
                    {
                        "CID": 123456,
                        "MolecularWeight": 642.75,
                        "XLogP": 5.4,
                        "TPSA": 152.3,
                        "HBondDonorCount": 5,
                        "HBondAcceptorCount": 11,
                        "ConnectivitySMILES": "O=C(O)C1=CC=CC=C1O",
                        "InChIKey": "BSYNRYMUTXBXSQ-UHFFFAOYSA-N"
                    }
                ]
            }
        });

        let parsed = parse_pubchem_properties("peripheral_drug", &fixture).expect("parsed");
        assert_eq!(parsed.cid, 123456);
        assert_eq!(parsed.molecular_weight_da, Some(dec!(642.75)));
        assert_eq!(
            parsed.canonical_smiles.as_deref(),
            Some("O=C(O)C1=CC=CC=C1O")
        );
        assert_eq!(parsed.cns_mpo_score, Some(dec!(0.00)));
        assert_eq!(parsed.bbb_permeability_tier, CnsPermeabilityTier::Low);
        assert_eq!(parsed.estimated_kpuu, dec!(0.03));
    }

    #[test]
    fn returns_none_on_empty_or_malformed_pubchem_payload() {
        assert!(parse_pubchem_properties("missing", &json!({})).is_none());
        assert!(
            parse_pubchem_properties("empty", &json!({ "PropertyTable": { "Properties": [] } }))
                .is_none()
        );
    }
}
