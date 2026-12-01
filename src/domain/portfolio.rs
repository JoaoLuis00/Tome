use serde::{Deserialize, Serialize};

use crate::domain::asset::Currency;
use crate::ids::PortfolioId;

/// Persisted container grouping a set of transactions under a name and base
/// reporting currency (defaults to `USD`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Portfolio {
    id: PortfolioId,
    name: String,
    base_currency: Currency,
}

impl Portfolio {
    pub fn new(name: impl Into<String>) -> Self {
        Self::with_base_currency(name, Currency::Usd)
    }

    pub fn with_base_currency(name: impl Into<String>, base_currency: Currency) -> Self {
        Self {
            id: PortfolioId::new(),
            name: name.into(),
            base_currency,
        }
    }

    pub(crate) fn from_stored(id: PortfolioId, name: String, base_currency: Currency) -> Self {
        Self {
            id,
            name,
            base_currency,
        }
    }

    pub fn id(&self) -> PortfolioId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn base_currency(&self) -> Currency {
        self.base_currency
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_portfolio_defaults_to_usd() {
        let portfolio = Portfolio::new("Main");
        assert_eq!(portfolio.name(), "Main");
        assert_eq!(portfolio.base_currency(), Currency::Usd);
    }

    #[test]
    fn portfolio_can_specify_base_currency() {
        let portfolio = Portfolio::with_base_currency("Euro", Currency::Eur);
        assert_eq!(portfolio.base_currency(), Currency::Eur);
    }
}
