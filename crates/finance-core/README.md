# Pennyglide finance-core

A small pure Rust library now shared by the **Axum** backend and the
**isolated Tauri IPC experiment**, on the private experimental branch.

No SQLite, Tauri, Axum, OS keyring, Gmail, market data, or network
dependencies belong in this crate. It uses serde only.

## Shared API

- MoneyState: exactly the current dashboard balance JSON field names.
- Totals: integer income and expense amounts.
- BalanceParts: trusted SQL adapter inputs.
- compose_money_state(BalanceParts): original saturation, available
  balance, reserved-goal and unfunded-goal projection.
- transaction_totals(): total aggregation of income/expense rows.

Both backend-rust/src/main.rs and the synthetic Tauri
finance_adapter.rs use the shared MoneyState/Totals types and
projection functions. It avoids duplicating the final money
calculation and duplicated JSON DTO declarations.

**Important limitation:** source-specific SQL remains in the Axum
adapter. The opening/current anchor date + ID predicate for selecting
transactions has not moved into finance-core, because changing the
database query before full native regression tests would risk
double-counting historical backfill. Tauri still reads **only**
its synthetic fixture and is not connected to real Pennyglide data.

## Test on a Windows/Rust machine (owner later)

    cd crates/finance-core
    cargo test
    cd ../../backend-rust
    cargo test --locked
    cd ../experiments/tauri-ipc-poc/src-tauri
    cargo test

The backend Cargo.lock v4 was updated with the local path dependency
entry only. On a machine with cargo, check that cargo test --locked
accepts the lockfile; if not, stop and reconcile the lock without
blindly upgrading third-party crates.

## Non-native tests (already run)

    python3 crates/finance-core/tests/parity.test.py
    python3 experiments/tauri-ipc-poc/tests/contract.test.py
    node experiments/tauri-ipc-poc/tests/ui.test.mjs

These check the original SQL inclusion predicate against independent
Python reference scenarios, API field names, dependency paths and
synthetic UI/DB behavior. **They do not compile Rust** and are not a
substitute for the three cargo test commands.

Do not merge this experiment to the production branch without actual
Rust compilation, Axum/IPC parity tests and owner's Windows review.
