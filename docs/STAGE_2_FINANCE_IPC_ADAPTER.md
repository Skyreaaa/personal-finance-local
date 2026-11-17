# Pennyglide — Stage 2 finance read adapter contract

Status: experimental and synthetic only.
Branch: feat/pennyglide-tauri-ipc-poc
No release candidate, real database access, network API or production
financial calculation has been migrated.

## What was implemented

This experiment adds a separate finance_adapter.rs to the Tauri
proof of concept and two main-window-only IPC commands:

| IPC command | No input arguments | Response | Backing source |
| --- | --- | --- | --- |
| get_finance_overview_preview | Yes | FinanceOverviewPreview | Synthetic SQLite |
| get_finance_transactions_preview | Yes | At most 10 TransactionPreview records | Synthetic SQLite |

These supplement the existing get_demo_snapshot command.
The experiment's SQLite file is located in the Tauri app-local data
directory and must pass a synthetic marker check. It is opened
READ-ONLY by the adapter; callers cannot supply a path or SQL string.

Frontend rejects results not explicitly tagged synthetic-only, rejects
unsafe numbers and unknown balance modes, and shows an error instead
of silently using real-looking values. Text is rendered using
textContent only. No network request, browser credentials or separate
finance microservice is used.

## Contract alignment with actual Pennyglide source

Source audit (current private feature branch):
- backend-rust/src/main.rs: MoneyState, Totals, Transaction, money_state,
  transactions, and /api/dashboard implementation.
- frontend/src/types.ts: MoneyState, Transaction, Dashboard definitions.

The synthetic FinanceOverviewPreview mirrors the **field names**
of MoneyState and Totals, not the complete Dashboard contract:

- MoneyState: bank_balance, estimated_balance, net_change, balance_mode,
  anchor_date, reserved, available, unfunded, last_verified
- Totals: income, expense
- Additional metadata: source=synthetic-only, data_mode=synthetic,
  transaction_count

TransactionPreview is intentionally a SUBSET of the canonical
Transaction DTO (id, kind, amount); it is not a replacement for the
full personal transaction history or its categorization fields.

The fixture supports only synthetic opening-balance semantics:
  bank_balance = 1,000,000
  income = 500,000
  expense = 125,000
  net_change = +375,000
  estimated_balance = 1,375,000
  reserved = 0
  available = 1,375,000

The production money_state() has two materially different modes:
1. opening: all recorded incomes and expenses affect the estimate.
2. current: account_balance is a confirmed snapshot and
   balance_anchor_date + balance_anchor_id determine which *later*
   rows may affect that estimate; earlier backfill must not be
   charged twice.

This experiment does NOT duplicate the production current-mode rule.
Porting it independently would risk divergent balances and loss of
financial correctness, even if the UI looked identical.

## Recommended extraction architecture (NOT authorized/implemented)

Target direction, subject to review after native PoC succeeds:

    Existing Axum routes ----------.
                                    |
                                    v
                           finance-core (Rust)
                          pure finance computations
                          + typed data services
                                    ^
                                    |
    Tauri capability-limited IPC --'

Migration gates:
1. Preserve existing SQLite v2 schema and migration/backup safety.
2. Extract the existing money_state and transaction-related queries
   into a tested, reusable Rust service, not a second SQL implementation.
3. Keep Axum endpoint responses identical (backward compatibility).
4. Add a thin Tauri IPC adapter with explicit window permissions and
   read-only commands first; compare bytes/fields against Axum from
   the SAME sanitized fixture.
5. Add parity fixtures for opening/current balance, date/ID anchors,
   old Gmail backfill, goal reservation, 0/negative balances, and
   transaction review flags. All amounts remain integer rupiah.
6. Treat Gmail OAuth, XLSX export, market-data licenses and
   investment transactions as separate security-reviewed migrations.
7. After compatibility testing and explicit approval, switch only
   a narrowly scoped UI component at a time from HTTP to native IPC.
8. Keep fallback/rollback and user-data backup paths until full
   Windows acceptance passes.

## Tests already executed in non-Windows sandbox

- JavaScript syntax check passed.
- Mock IPC UI scenarios passed (normal browser, success, refusal,
  malicious source, oversized list, error).
- SQLite fixture SQL and adapter SELECT were executed via Python
  sqlite3 against deterministic synthetic records.
- A source-level contract test compared MoneyState field names to
  the **actual** Pennyglide Rust and frontend code.
- Tauri v2 configuration was previously checked against the official
  schema, but the newly added Rust adapter was NOT compiled yet.

Not tested: native Rust, Windows WebView2, command routing in a real
desktop shell, NTFS file ACLs, actual application finance parity,
Gmail consent or an installer. All remain owner-deferred or later-gated.

Manual owner test instructions, expected outcomes and evidence
template: docs/STAGE_2_OWNER_VALIDATION_CHECKLIST.md.


## Shared finance-core extraction status

A pure crate now exists at crates/finance-core with the single
MoneyState/Totals DTO definitions and compose_money_state /
transaction_totals functions. The Axum dashboard and Tauri's
synthetic finance adapter both consume this crate on the isolated
experimental branch.

The original opening/current balance SQL query still runs in
backend-rust. It has NOT been moved to Tauri or changed. Therefore
this is shared balance *projection*, not a complete shared SQL
finance service. See [Shared Finance Core](STAGE_2_SHARED_FINANCE_CORE.md)
and new owner-deferred validation steps F1–F8.
