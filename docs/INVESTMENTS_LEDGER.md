## v6: RDN corrections, application footer, language options

- The pooled brokerage cash card accepts a dated **actual RDN cash**
  reconciliation even after dividend and reinvestment records exist.
  The first verified snapshot is recorded separately from historical
  contributions (never copy Rp24m capital into RDN).
- Correcting a verified snapshot requires a reason (4–200 characters).
  Previous and updated amount/date and reason are appended to
  investment_pool_cash_revisions and displayed in the Investments card.
  Existing dividend, opening shares and reinvestment entries are unchanged.
  Same-value/same-date resubmission is idempotent.
- After each correction, the backend replays only cash events after
  the dated snapshot. If later recorded purchases would make RDN
  negative, the entire correction is rolled back.
  In the absence of a verified broker snapshot, dividend minus
  reinvestment remains marked as unverified recorded cash.
- SQLite v5 to v6 upgrade is additive and uses an integrity-verified
  pre-upgrade backup. Historical capital is never automatically RDN.
- A minimal global footer uses existing PennyGlide tokens and provides
  local-first context. An Indonesian/English language control persists
  in localStorage under pennyglide.language and sets document lang.
  Navigation, major page labels and pooled-investment controls are
  localized. Some technical diagnostics and backend messages can still
  appear in their original language; no automatic translation is assumed.
- Verify mobile/desktop layout, dark mode, cash editing and both language
  variants on the user's Windows environment after pulling this branch.

---

## Pooled investment model (current Investments UI)

The previous per-investor transaction ledger is preserved in SQLite for
recovery and compatibility, but its tabs and entry forms are no longer shown.
Never delete legacy tables to simplify the Investments screen.

- Historical contributions for Rianti (Rp4,000,000), Suastika (Rp15,000,000),
  Rafha (Rp3,000,000), and Gilang (Rp2,000,000) establish 16.6667%, 62.5%,
  12.5%, and 8.3333% economic ownership of the pooled portfolio.
  The actual amounts are queried from active contribution events. Historical
  contributions are **NOT current brokerage cash**.
- Opening shares require only total current lots and one overall average buy
  per ticker. No past buy prices or investor-specific historical lots are
  invented. Legacy trades are not double-counted.
- Dividend neto masuk **cash/RDN sekuritas tercatat** otomatis pada tanggal
  pembayaran, termasuk dividen historis. Aplikasi langsung menghitung
  total cash yang berasal dari dividen minus reinvestasi. Tanpa snapshot broker,
  angka ini diberi status dividend_ledger_only: **hasil pencatatan**, bukan
  saldo bank/sekuritas yang sudah diverifikasi. Kontribusi modal historis
  tetap BUKAN dana likuid RDN.
- Operator boleh mengisi **snapshot saldo RDN aktual** pada tanggal tertentu
  ketika memiliki informasi broker. Setelah itu hanya dividen dan pembelian
  bertanggal **sesudah** snapshot yang menambah/mengurangi cash tersebut.
  Transaksi historis pada/sebelum snapshot tetap memengaruhi riwayat dividen,
  lot dan cost basis, tetapi tidak diakui dua kali sebagai arus kas baru.
- Hak dividen neto tiap investor dihitung dari persentase modal dan disimpan
  secara permanen pada setiap catatan, dengan pembulatan terbesar/sisa rupiah.
- Reinvestasi dividen mengambil dana dari jumlah dividen yang **telah dibayar
  pada atau sebelum tanggal transaksi**, dikurangi reinvestasi yang sudah
  dicatat. Tidak boleh menggunakan pembayaran dividen yang tanggalnya lebih
  baru. Reinvestasi tidak memerlukan snapshot RDN awal jika kas berasal dari
  dividen tercatat; bila snapshot RDN ada sebelum tanggal transaksi, saldo
  tersebut juga harus cukup. Input pembelian wajib lot utuh, harga/lembar
  dan fee. Untuk pembelian yang terjadi setelah tanggal snapshot posisi
  awal, cost basis dan total lot gabungan naik, persentase investor tetap.
  Untuk reinvestasi historis pada/sebelum snapshot, operator harus
  mengonfirmasi bahwa lot dan biaya pembelian SUDAH TERMASUK dalam posisi
  awal. Pencatatan historis hanya mengurangi cash/dividen dan menambah
  riwayat; total lot, average buy, dan cost basis tidak berubah.
  Jika belum termasuk, operator harus merekonsiliasi snapshot, bukan
  menggandakan posisi.
- Contoh terkonfirmasi: BMRI 67 lot pada 18 November 2026 sudah mencakup
  7 lot reinvestasi tanggal 23 Oktober 2026. 7 x 100 x Rp3.860 ditambah fee
  Rp4.088 = Rp2.706.088. Dengan included_in_opening=true, biaya
  dibukukan sebagai penggunaan dividen, tanpa menaikkan 67 lot atau
  mengubah average buy dan cost basis gabungan.
- Schema v5 menambahkan investment_pool_opening_inclusions secara
  non-destruktif untuk menghubungkan pembelian historis dengan snapshot.
  API menerima included_in_opening (default false) dan memerlukan
  konfirmasi eksplisit untuk pembelian yang mendahului posisi awal.
  Pembatalan snapshot dengan transaksi historis terkait ditolak;
  migrasi v4 ke v5 membuat backup SQLite terverifikasi sebelum perubahan.
- Contoh rekonsiliasi (jika seluruh dividen telah dibayar sebelum tanggal beli):
  Rp2.897.741 dividen tercatat dikurangi 7 lot BMRI pada Rp3.860/lembar
  ditambah fee Rp4.088 (= Rp2.706.088) menghasilkan kas dividen tercatat
  Rp191.653. Angka itu baru dianggap saldo RDN aktual jika cocok dengan
  laporan sekuritas.
- Unrealized P/L = dated last close * shares - pooled cost basis.
  Individual unrealized gains/losses and estimated economic equity are
  allocated using each investor's proportional capital weight. Equity
  includes actual brokerage cash once; never adds historic contributions again.
- The EOD connector requires the Pennyglide backend environment variables
  PENNYGLIDE_EOD_API_CO_ID_KEY and PENNYGLIDE_EOD_LICENSE_CONFIRMED=true,
  an active ticker, then manual refresh or
  PENNYGLIDE_EOD_AUTO_REFRESH=true. Key presence alone is not a successful
  quote. The UI displays last EOD dates and diagnostic error codes.
- Old BUY/SELL records are preserved, but deliberately omitted from the pooled
  position if their economic effect cannot be reconciled with the opening lot
  snapshot. The new UI shows an unreconciled-record warning.
- Routes: GET /api/investments/pool; POST /api/investments/pool/cash,
  /api/investments/pool/dividends, and /api/investments/pool/reinvestments.
  Existing historical API routes remain for data recoverability.

**Migration:** v3 to v4 is additive, with verified SQLite pre-upgrade backup.
An actual RDN opening snapshot is optional for a dividend-funded portfolio.
Recorded dividends immediately credit tracked cash; verified as-of RDN cash is
still a separate optional reconciliation control. Transactions recorded on/before
that snapshot are not replayed a second time into actual cash. The reinvest
form shows the eligible amount at the selected purchase date and a funding
shortfall if applicable. Real broker cash remains unverified until reconciled.

---

# Pennyglide Investments Ledger — Manual Internal Accounting

This feature adds an accounting-oriented portfolio tracker for a **single personally
registered brokerage account** (default: Ajaib) with internal allocations by participant.
These allocations do **not** legally create securities ownership for other people.
Verify the brokerage rules and applicable OJK/regulatory requirements **before**
pooling other people's funds in a personal brokerage account.

## Opt-in workspace module (default OFF)

- **Investments is disabled by default**, even for older local databases
  that already contain investment records. This is an intentional preference,
  not an automatic data reset.
- Open **Workspace modules** (desktop sidebar footer or mobile More menu),
  then switch Investments **On** in a personal workspace.
- The investment tab becomes available in desktop and mobile navigation.
  The brokerage, holdings, EOD status, and investment Excel export
  remain inaccessible while the module is Off.
- Switch Off in Workspace modules at any time. Existing brokerage selection,
  participants, virtual capital, trade allocations, manual prices and
  audit records are **preserved**, not deleted or reset.
- The choice is saved under the investments_enabled key of the current
  local SQLite workspace; it survives browser and Rust restarts.
- Investment HTTP endpoints (including XLSX export and quote refresh)
  return HTTP 409 when disabled. Background EOD refresh also pauses.
  The feature preference endpoint is local-token protected; it is not
  multi-user authentication. Other finance features work independently.
- In the demo workspace the toggle remains unavailable to prevent
  mixing demo figures with actual investment records.

## What works

On the enabled Investments tab, after saving a supported brokerage selection in the
personal workspace:

1. Add participant aliases (no identity/bank numbers requested).
2. Record **Opening Portfolio Position** per ticker: an as-of date, the
   portfolio-wide number of lots currently held and its broker-reported average
   buy (up to two decimal IDR/share). **No historical BUY records or per-investor
   lot reconstruction are required.** If the per-investor breakdown is unknown,
   omit allocations entirely: the full opening position is marked **unallocated**
   and still contributes to total pooled cost basis, market value and unrealized
   P/L. It contributes **zero** individual investor lots or P/L, since those
   numbers cannot be verified. If independently known, an exact whole-lot
   allocation across investors remains supported by the API. Opening positions
   are **not** recorded as BUYs or capital contributions.
   Separately record each investor's initial **remaining brokerage cash/RDN**,
   including an explicit zero balance, before normal trading/capital activity.
3. Record virtual capital contributions and withdrawals with dated notes.
4. Record manual IDX share buys and sells with unit IDR prices, lot totals,
   broker fees, and exact allocations per participant.
5. Record dated manual market quotes. An optional license-gated vendor
   EOD adapter exists but is OFF until vendor permission and API credentials
   are configured. It is never a real-time trading-price feed.
6. View each participant's virtual cash, lots, cost basis, unrealized profit/loss
   when priced, and realized P/L; view consolidated holdings by ticker.
7. Download a real XLSX workbook in Investments or through Reports.
8. Download a **separate** personal finance XLSX in Reports, without combining
   all pooled assets with the account holder's personal net worth.
9. Reverse the **latest active stock trade** or **latest recorded cash movement**
   with an explicit correction reason and confirmation. Original rows remain
   stored, and the active ledger is recalculated. Corrections that would leave
   negative participant virtual cash are rejected. Re-enter corrected details
   as a new record.
10. View the correction audit journal and its Excel sheet. This is an
   application-level local audit, not a cryptographically tamper-proof audit.

### Important behavior

- **One IDX lot = 100 shares** in this module. No fractional lots.
- All values are rounded to whole rupiah for fees; calculations and cost basis
  use integer rupiah, not floating-point money.
- Capital contributions, withdrawals, buys and sells remain manual
  records. Prices are manual by default or optional verified EOD; Pennyglide
  does not transfer funds, place orders or access brokerage trading accounts.
- Trade allocations must add up to the exact lots on the overall trade.
- Each investor must have sufficient virtual cash (buy) or allocated shares (sell).
- Buy fees become part of that investor's cost basis, divided proportionally by
  shares, with the remainder applied to the final participant.
- Sell fees reduce proceeds. Remaining cost basis uses weighted-average cost
  per investor and ticker (rounding remainder remains until final disposal).
- Realized P/L = net proceeds - basis released. Unrealized P/L = dated
  manual/EOD market value minus remaining cost basis. Do not sum unrealized
  returns when any active ticker has no price.
- Opening positions require only **total lots and portfolio-wide average
  buy** when the historical investor split is unavailable. Such a holding is
  displayed as **unallocated** in the pooled position table, not assigned to a
  participant or misreported as the named account holder's personal wealth.
  The backend still supports a fully known, exact whole-lot allocation via API.
  A ticker cannot already have an active trade or opening snapshot. Average buy
  is preserved as integer cents; pooled cost basis is stored in integer rupiah.
  The opening position represents **existing assets**, not a reconstructed BUY
  or a cash debit. Selling an unallocated position through the investor-specific
  trade ledger is deliberately blocked until ownership is reconciled; this
  prevents fictitious investor-level realized P/L.
- The 'Posisi Awal' Excel sheet includes **unallocated ticker-level** rows when
  no participant lot breakdown exists. Pooled valuation includes these assets;
  individual investor summaries do not claim them.
- Initial broker/RDN cash is independent from the personal expense ledger
  and from future capital contributions. One active snapshot per investor is
  allowed, only while they have no dependent active cash movements or trades.
- Opening stock/cash snapshots can be reversed with a reason only after their
  dependent active transactions are reversed. The originals are retained
  (soft void) and the correction is added to a dedicated opening-audit journal.
- Recording a new brokerage account selection is disallowed after any stock
  trade or historical opening snapshot exists, even when subsequently reversed.
- Records are append-only in this phase: **record trades in chronological
  order**; backdated trades preceding the latest one are rejected.
- Request IDs make accidental repeated form submissions idempotent.
- The brokerage company cannot be switched after trades exist; this avoids
  misrepresenting historic account identity.
- Dividends, corporate actions, splits, taxes beyond manually supplied
  broker fees, automated broker reconciliation, unrestricted historical edits
  or production-verified real-time market data are not implemented.
- Correction is limited to the most recent active trade or cash record;
  it writes an immutable-in-application reversal entry, UTC timestamp,
  reason and snapshot of original transaction. Reverse in reverse order.
- The internal pooled ledger is **not linked automatically** to the main
  personal finance transaction ledger. Doing so without separate liability
  accounting would overstate the owner's wealth or double count transfers.

## Excel reports

### Investments: GET /api/investments/report.xlsx

The local browser downloads a workbook with **eleven worksheets**:

1. Ringkasan — pooled cash, remaining basis, manual valuations and P/L.
2. Per Investor — participant-level virtual cash, cost basis, value and profit.
3. Kepemilikan — per-investor ticker shares/lots, prices and P/L.
4. Per Ticker — company-level total lots across all investors.
5. Riwayat Transaksi — dated buy/sell executions and fees.
6. Alokasi Lot — per-trade, per-investor allocations and realized basis/P/L.
7. Mutasi Modal — virtual contributions and withdrawals with a sum formula.
8. Riwayat Harga — daily/manual quote history, as-of dates and source.
9. Posisi Awal — manually entered existing stocks and broker/RDN cash,
   as-of dates, investor allocations and integer-rupiah cost basis.
10. Audit Koreksi — reason, UTC timestamp, transaction ID and action, including
    reversals of opening stock/cash snapshots.
11. Catatan Laporan — accounting basis, source, risks and limitations.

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
- POST /api/investments/opening/positions — request_id, ticker, date,
  lots, average_buy (string, up to 2 decimals), allocations (empty [] for
  unknown history, or fully known [{participant_id,lots}]), note
- POST /api/investments/opening/cash — request_id, participant_id,
  date, amount (whole IDR, may be 0), note
- POST /api/investments/opening/positions/{id}/reverse — reason
- POST /api/investments/opening/cash/{id}/reverse — reason
- POST /api/investments/participants — name
- POST /api/investments/cash — request_id, participant_id, direction,
  amount, date, note
- POST /api/investments/trades — request_id, side, ticker, date, price,
  lots, fee, allocations [{participant_id,lots}], note
- POST /api/investments/quotes — ticker, price, as_of
- GET /api/investments/market-data/status — reports default manual or
  configured vendor EOD mode, source/as-of dates and stale flags
- POST /api/investments/market-data/refresh — optional vendor EOD refresh,
  only after API key and entitlement rights are confirmed
- POST /api/investments/trades/{id}/reverse — required reason
- POST /api/investments/cash/{id}/reverse — required reason
- GET /api/investments/report.xlsx
- GET /api/reports/export.xlsx

All routes bind to loopback only and write to local SQLite; do not publish
the API or expose it over a public tunnel without adding authentication.
The default Rust port is 9998. PENNYGLIDE_API_PORT can override the port for
isolated tests but the standard frontend proxy still expects 9998.

## Live and delayed IDX market data

Default production status: NOT CONNECTED. Prices are manual until the
optional EOD adapter's private key and vendor entitlements are configured.
Only distinct held tickers are requested and sources remain labeled EOD,
never real-time. See [INVESTMENTS_MARKET_DATA.md](INVESTMENTS_MARKET_DATA.md).

## Tests and scope

Rust unit tests cover opening stock and RDN balances, exact cost basis
allocation and reversal guards, two-investor trade fee rounding, average
cost basis, partial/full sale, mixed P/L, idempotency, missing-price N/A,
cash overdraw, over-selling, wrong allocations and chronological validation.
Both Excel workbooks are verified as valid XLSX ZIP archives. A synthetic
HTTP end-to-end test on an isolated SQLite database verified account
selection, manual contributions, buy/sell, quote, calculations and export.

Manual visual, Windows-specific and real Ajaib account tests remain
unverified. No existing personal database, real mailbox or broker account
was modified as part of these synthetic tests.
