# Stage 2 — Shared finance-core extraction (experimental)

Status: SOURCE INTEGRATION COMPLETE IN EXPERIMENT BRANCH;
native compilation, Windows verification and real-data integration
NOT DONE.

Branch: feat/pennyglide-tauri-ipc-poc. This work does not modify
main or the existing feat/pennyglide-gmail-oauth application branch.

## Existing backend logic (verified source)

Original backend-rust/src/main.rs money_state() computes:
- bank_balance from settings/account_balance,
- data_mode and balance_mode from existing settings,
- net_change using the original SQL aggregate:
  opening mode includes all transactions,
  current mode includes only rows with date > anchor_date or
  date == anchor_date AND id > balance_anchor_id,
  other/demo mode contributes zero,
- reserved amount from goals SUM(allocated),
- available and unfunded amounts through i64 saturating arithmetic.

It is essential that a newly backfilled transaction with an older
date is NOT charged again after a current bank balance snapshot.

## Implemented architecture

                          crates/finance-core
                         (pure Rust + serde)
                        /                    \
                  backend-rust          Tauri IPC experiment
                 Axum /dashboard        synthetic-only fixture
                 current SQLite SQL     read-only SQLite query

Shared DTO and pure functions:
1. MoneyState, Totals and BalanceParts in one library.
2. compose_money_state() computes estimated, available and unfunded
   using the exact prior saturating rules.
3. transaction_totals() computes income and expense totals,
   ignoring kinds other than income/expense.
4. Axum keeps its original opening/current SQL and settings reads,
   then passes the results to the shared projection.
5. Tauri's get_finance_overview_preview consumes the same DTOs
   and projection from the existing synthetic-only demo file.

The two adapters can depend on different rusqlite versions because
finance-core itself has NO SQLite dependency. No migration,
connection string, database file, user credential or real API endpoint
has been changed or shared with Tauri.

## What is NOT extracted yet

- SQL predicates selecting current/opening transactions and
  balance anchor semantics (still canonical in backend SQL)
- Category rules, goals/allocations, review flags and full
  Transaction DTO with source identifiers
- Gmail OAuth, historical backfill checkpoint, keyring or sender rules
- Investments, brokerage ledger, XLSX export and stock EOD updates
- Native Tauri frontend of the actual Pennyglide app

Do not call this a complete production finance-core migration yet.
The shared projection/DTO work is the first controlled extraction.

## Evidence from available sandbox tests

- Six source-level/SQLite reference cases passed:
  opening, current date+ID anchor, older backfilled date with
  higher row ID, demo mode, absent anchor and negative balance.
- Shared-core field and Cargo path/lockfile static checks passed.
- Tauri synthetic SQL contract and existing 9/9 UI simulations
  passed without real financial data.
- Rust core has six new Rust unit tests for saturation,
  reservation, metadata and transaction totals; they are
  **written but not yet compiled** because this sandbox has
  no cargo/rustc toolchain.
- A local Rust native build and Windows WebView have NOT run.

## Mandatory future parity before merging

1. Run cargo test for finance-core, backend and Tauri on a
   supported Rust toolchain (owner's Windows checklist).
2. Confirm pinned backend Cargo.lock can be used with --locked;
   do not silently upgrade vulnerable dependencies.
3. Compare the pre-refactor /api/dashboard JSON and post-refactor
   response on IDENTICAL sanitized SQLite fixtures, including
   opening/current/old backfill/goal reserve/overflow edge cases.
4. Compare Excel/CSV reports, category totals, review status and
   investment opt-in behavior on the same sanitized fixture.
5. Confirm failed DB opening, malformed settings, invalid anchor
   and corrupted fixture error states behave as before.
6. Verify no real or synthetic data is overwritten when Tauri
   starts or closes; validate Windows file ACLs and single-instance
   behavior.
7. Only after the tests and explicit architecture approval,
   discuss moving more SQL/query code into shared services.

Full owner test procedures and pending statuses:
docs/STAGE_2_OWNER_VALIDATION_CHECKLIST.md.
