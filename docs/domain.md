# Domain Model

Core entities, invariants, and boundaries for Sextant.

## Core Principles

1. **Event-sourced ledger:** Only `Portfolio`, `Asset`, and `Transaction` are persisted. `Position`, `PositionValuation`, and `PortfolioSnapshot` are pure Engine outputs regenerated on demand.
2. **Exact money:** All monetary and quantity values use `rust_decimal::Decimal` — never `f64`.
3. **Time-ordered IDs:** `PortfolioId`, `AssetId`, and `TransactionId` are UUIDv7 newtypes over `Uuid`. Sorting transactions by `(date, id)` deterministically orders same-day entries by creation time.
4. **Pure Engine:** `build_holdings` and `generate_snapshot` are deterministic and side-effect free. `build_holdings` sorts per-asset transactions by `ordering_key()` internally so callers never have to pre-sort.

---

## Entities

### `Portfolio` (`src/domain/portfolio.rs`)
Persisted container for a set of transactions.
- `id: PortfolioId`
- `name: String`
- `base_currency: Currency` (defaults to `Currency::Usd`)

### `Asset` (`src/domain/asset.rs`)
Static descriptive metadata for a tradable instrument.
- `id: AssetId` (UUIDv7; uniqueness on `(ticker, exchange)` enforced by SQLite)
- `ticker: Ticker` (trimmed & uppercased newtype over `String`)
- `name: String`
- `exchange: String`
- `currency: Currency` (`Usd`, `Eur`, `Gbp`, `Chf`, `Jpy`)
- `asset_type: AssetType` (`Stock`, `Etf`)
- `yahoo_symbol: Option<String>` (provider symbol override, e.g. `"VWCE.DE"` for XETRA; falls back to `ticker` via `Asset::market_symbol()`)
- `isin: Option<String>`
- `sector`, `industry`, `country: Option<String>`

### `Transaction` (`src/domain/transaction.rs`)
Immutable trade/event record belonging to a portfolio and asset.
- `id: TransactionId` (UUIDv7)
- `portfolio_id: PortfolioId`
- `asset_id: AssetId`
- `date: NaiveDate`
- `transaction_type: TransactionType`:
  - `Buy { quantity, price, fee }` (buy fee added to cost basis)
  - `Sell { quantity, price, fee }` (sell fee deducted from net proceeds)
  - `Dividend { amount, tax }` (gross dividend and withholding tax; `net = amount - tax`)
  - `Split { ratio }` (scales held quantity while keeping total cost basis unchanged)
- `fx_rate: Option<Decimal>` (optional historical rate from asset currency → portfolio base currency on `date`; falls back to spot FX rate when absent)
- `notes: Option<String>`

### `Position` & `PositionValuation` (`src/domain/position.rs`)
- `Position` (native currency): `asset_id`, `quantity`, `average_cost`, `cost_basis`, `realized_pnl`, `gross_dividends`, `dividend_tax` (with `net_dividends()`).
  - `cost_basis` is tracked directly during replay and `average_cost = cost_basis / quantity` (zero when closed) to prevent repeating-decimal drift.
  - Full exit (`quantity == 0`) resets `cost_basis` and `average_cost` to zero while preserving cumulative `realized_pnl` and dividends.
- `PositionValuation`: pairs `Position` with spot `current_price` and `fx_rate` to expose both **native-currency** (`market_value`, `unrealized_pnl`, `total_return()`) and **base-currency** (`base_cost_basis`, `base_market_value`, `base_unrealized_pnl`, `base_realized_pnl`, `base_net_dividends()`, `base_total_return()`) figures.

### `PortfolioSnapshot` (`src/domain/snapshot.rs`)
Point-in-time valuation output of `generate_snapshot` in `base_currency`:
- `generated_at: DateTime<Utc>`
- `base_currency: Currency`
- `positions: Vec<PositionValuation>` (open positions sorted deterministically by `asset_id`)
- `total_cost_basis`, `total_market_value`, `total_realized_pnl`, `total_unrealized_pnl`, `total_gross_dividends`, `total_dividend_tax`
- Derived helpers: `total_net_dividends()`, `total_pnl()`, `total_return()`

### `MarketData` & `FxRates` (`src/market_data.rs`)
External inputs to the Engine (intentionally outside `domain/`):
- `MarketData { asset_id, price, as_of }`
- `FxRates`: `(Currency, Currency) -> Decimal` with identity (`1`), direct, and inverse (`1 / r`) lookup; Yahoo convention `"{FROM}{TO}=X"`.
