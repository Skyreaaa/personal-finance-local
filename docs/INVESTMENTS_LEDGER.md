# Pennyglide Investments Ledger — Manual Internal Accounting

This feature adds an accounting-oriented portfolio tracker for a **single personally
registered brokerage account** (default: Ajaib) with internal allocations by participant.
These allocations do **not** legally create securities ownership for other people.
Verify the brokerage rules and applicable OJK/regulatory requirements **before**
pooling other people's funds in a personal brokerage account.

## What works

On the Investments tab, after saving a supported brokerage selection in the
personal workspace:

1. Add participant aliases (no identity/bank numbers requested).
2. Record virtual capital contributions and withdrawals with dated notes.
3. Record manual IDX share buys and sells with unit IDR prices, lot totals,
   broker fees, and exact allocations per participant.
4. Record optional, dated **manual** market quotes. Quotes do not come from
   IDX, Ajaib, or any real-time API. Every saved revision is journaled, and
   older as-of dates cannot overwrite a newer quote.
5. View each participant's virtual cash, lots, cost basis, unrealized profit/loss
   when priced, and realized P/L; view consolidated holdings by ticker.
6. Download a real XLSX workbook in Investments or through Reports.
7. Download a **separate** personal finance XLSX in Reports, without combining
   all pooled assets with the account holder's personal net worth.
8. Reverse the **latest active stock trade** or **latest recorded cash movement**
   with an explicit correction reason and confirmation. Original rows remain
   stored, and the active ledger is recalculated. Corrections that would leave
   negative participant virtual cash are rejected. Re-enter corrected details
   as a new record.
9. View the correction audit journal and its Excel sheet. This is an
   application-level local audit, not a cryptographically tamper-proof audit.

### Important behavior

- **One IDX lot = 100 shares** in this module. No fractional lots.
- All values are rounded to whole rupiah for fees; calculations and cost basis
  use integer rupiah, not floating-point money.
- Capital contributions, withdrawals, buys, sells and prices are **manual
  records**. Pennyglide does not transfer funds, place trades or access broker APIs.
- Trade allocations must add up to the exact lots on the overall trade.
- Each investor must have sufficient virtual cash (buy) or allocated shares (sell).
- Buy fees become part of that investor's cost basis, divided proportionally by
  shares, with the remainder applied to the final participant.
- Sell fees reduce proceeds. Remaining cost basis uses weighted-average cost
  per investor and ticker (rounding remainder remains until final disposal).
- Realized P/L = net proceeds - basis released. Unrealized P/L = manual
  market value - remaining cost basis. **Do not** sum unrealized returns when
  any active ticker has no price.
- Records are append-only in this phase: **record trades in chronological
  order**; backdated trades preceding the latest one are rejected.
- Request IDs make accidental repeated form submissions idempotent.
- The brokerage company cannot be switched after trades exist; this avoids
  misrepresenting historic account identity.
- Dividends, corporate actions, splits, taxes beyond manually supplied
  broker fees, automated broker reconciliation, unrestricted historical edits
  and live market data providers are not implemented.
- Correction is limited to the most recent active trade or cash record;
  it writes an immutable-in-application reversal entry, UTC timestamp,
  reason and snapshot of original transaction. Reverse in reverse order.
- The internal pooled ledger is **not linked automatically** to the main
  personal finance transaction ledger. Doing so without separate liability
  accounting would overstate the owner's wealth or double count transfers.

## Excel reports

### Investments: GET /api/investments/report.xlsx

The local browser downloads a workbook with **nine worksheets**:

1. Ringkasan — pooled cash, remaining basis, manual valuations and P/L.
2. Per Investor — participant-level virtual cash, cost basis, value and profit.
3. Kepemilikan — per-investor ticker shares/lots, prices and P/L.
4. Per Ticker — company-level total lots across all investors.
5. Riwayat Transaksi — dated buy/sell executions and fees.
6. Alokasi Lot — per-trade, per-investor allocations and realized basis/P/L.
7. Mutasi Modal — virtual contributions and withdrawals with a sum formula.
8. Audit Koreksi — reason, UTC timestamp, transaction ID and action.
9. Catatan Laporan — accounting basis, source, risks and limitations.

### Personal finance: GET /api/reports/export.xlsx

Five worksheets: Ringkasan Keuangan, Arus Kas Bulanan, Buku Transaksi,
Tujuan Tabungan and Catatan. Reported income and spending follow only the
transactions already recorded in personal SQLite.

Both reports use styled headers, numeric IDR formats, actual spreadsheet
date cells, frozen table headers, filters, printable page headers/footers and
an explicit **UNAUDITED INTERNAL RECORD** note. They are **not** official
broker confirmations, bank statements, audited financial statements or a
claim of compliance with all financial reporting standards.

## API

- GET /api/investments/ledger
- POST /api/investments/participants — name
- POST /api/investments/cash — request_id, participant_id, direction,
  amount, date, note
- POST /api/investments/trades — request_id, side, ticker, date, price,
  lots, fee, allocations [{participant_id,lots}], note
- POST /api/investments/quotes — ticker, price, as_of
- GET /api/investments/market-data/status — confirms manual-only mode,
  live connection false and quote dates for active holdings
- POST /api/investments/trades/{id}/reverse — required reason
- POST /api/investments/cash/{id}/reverse — required reason
- GET /api/investments/report.xlsx
- GET /api/reports/export.xlsx

All routes bind to loopback only and write to local SQLite; do not publish
the API or expose it over a public tunnel without adding authentication.
The default Rust port is 9998. PENNYGLIDE_API_PORT can override the port for
isolated tests but the standard frontend proxy still expects 9998.

## Live and delayed IDX market data

Current status: **NOT CONNECTED**. Prices come exclusively from users.
The UI shows manual-only market data mode and the price as-of date.
For a future licensed integration, refresh only distinct held tickers,
and label quotes live, delayed or EOD based on entitlement and timestamps.
See [INVESTMENTS_MARKET_DATA.md](INVESTMENTS_MARKET_DATA.md).

## Tests and scope

Rust unit tests cover two-investor allocation and fee rounding, average
cost basis, partial/full sale, mixed P/L, idempotency, missing-price N/A,
cash overdraw, over-selling, wrong allocations and chronological validation.
Both Excel workbooks are verified as valid XLSX ZIP archives. A synthetic
HTTP end-to-end test on an isolated SQLite database verified account
selection, manual contributions, buy/sell, quote, calculations and export.

Manual visual, Windows-specific and real Ajaib account tests remain
unverified. No existing personal database, real mailbox or broker account
was modified as part of these synthetic tests.
