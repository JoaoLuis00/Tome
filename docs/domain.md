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
- `transaction_type: TransactionType` (`Buy { quantity, price }`, `Sell { quantity, price }`; Phase 2 adds fees, `Dividend`, `Split`)
- `notes: Option<String>`

### `Position` & `PositionValuation` (`src/domain/position.rs`)
- `Position`: `asset_id`, `quantity`, `average_cost`, `cost_basis`, `realized_pnl`.
  - `cost_basis` is tracked directly during replay and `average_cost = cost_basis / quantity` (zero when closed) to prevent repeating-decimal drift.
  - Full exit (`quantity == 0`) resets `cost_basis` and `average_cost` to zero while preserving cumulative `realized_pnl`.
  - Only open positions (`quantity > 0`) appear in `PortfolioSnapshot::positions`, while closed positions still contribute to `PortfolioSnapshot::total_realized_pnl`.
- `PositionValuation`: wraps `Position` with `current_price`, `market_value = quantity * current_price`, `unrealized_pnl = market_value - cost_basis`.

### `PortfolioSnapshot` (`src/domain/snapshot.rs`)
Point-in-time valuation output of `generate_snapshot`:
- `generated_at: DateTime<Utc>`
- `positions: Vec<PositionValuation>` (sorted deterministically by `asset_id`)
- `total_cost_basis`, `total_market_value`, `total_realized_pnl`, `total_unrealized_pnl`
- Derived helper: `total_pnl() = total_realized_pnl + total_unrealized_pnl`

### `MarketData` (`src/market_data.rs`)
External price input to the Engine (intentionally outside `domain/`):
- `asset_id: AssetId`
- `price: Decimal`
- `as_of: DateTime<Utc>`
