# Pennyglide — Tauri 2 native IPC proof of concept

**EXPERIMENT ONLY.** This is not a Pennyglide desktop build,
production installer, release candidate or full application migration.

## Architecture

Local bundled HTML/JS -> Tauri native IPC get_demo_snapshot ->
Rust read-only SQLite query -> synthetic-only snapshot.

The only database is a separate deterministic SYNTHETIC fixture under
this experimental app's OS local-data directory:
pennyglide-ipc-poc-synthetic-only.sqlite3.

It contains a starting balance of Rp1,000,000, synthetic income of
Rp500,000 and expenses of Rp125,000; the displayed result should
be **Rp1,375,000** for three artificial transactions.

A fixture is created only using a NEW file name. If the file already
exists, a synthetic-only metadata marker is required before continuing;
an unrelated existing file is never rewritten or deleted. The UI may
invoke only a read-only snapshot function and cannot select a database
path or execute SQL. The command accepts calls only from the bundled
main window. No local HTTP server, email, stock API or personal finance
database is involved.

## Intentional limits

- No changes to Pennyglide's actual frontend/ or backend-rust/ code
- No Gmail/Google OAuth, real broker connection or private credentials
- No filesystem/shell/network plugins, updater, installer or signing
- No production app identifier; current identifier is for the PoC
- No claimed completed native build or Windows desktop acceptance

This small standalone frontend uses Tauri's global IPC binding for
simplicity with static bundled assets. For production, prefer typed
@tauri-apps/api imports and review all permissions. Only the IPC
protocol and the app's local assets are allowed by the CSP defined in tauri.conf.json. Tauri injects
its own script nonces/hashes; avoid a duplicate HTML meta policy.

## Windows owner testing (later)

First install the official Tauri 2 Windows development prerequisites:
Rust stable MSVC, Microsoft C++ Build Tools and WebView2. Do not
move your real Pennyglide data into this experiment.

From the repository root, run:

    cd experiments\tauri-ipc-poc\src-tauri
    cargo test

After installing the Tauri 2 CLI, open the PoC:

    cd experiments\tauri-ipc-poc
    cargo tauri dev

Click Read via Rust IPC. Expect Rp1,375,000. Opening the static HTML
directly in a normal browser must show the "Unavailable" state rather
than returning financial data. Confirm it never reads the real app DB.

## Acceptance criteria

- [x] Standalone branch, no original application modifications
- [x] Synthetic, fixed-path SQLite with fail-closed existing-file check
- [x] One read-only IPC command with window-label check
- [x] Frontend handles loading, failure, success and no-IPC state
- [x] Static JS syntax, 4/4 UI simulation, SQLite fixture contract
- [x] Official Tauri v2 config JSON schema validation
- [ ] Compile Tauri native backend and run Rust unit tests
- [ ] Run the actual Windows WebView2 IPC flow on the owner's laptop
- [ ] Review Windows local-data ACLs and desktop CSP
- [ ] Obtain explicit architecture approval before migrating the app

See docs/STAGE_2_TAURI_POC.md in this branch for tested status.

## Static checks (no Rust toolchain needed)

Run from experiments/tauri-ipc-poc:

    node --check ui/main.js
    node tests/ui.test.mjs
    python3 tests/contract.test.py

They test static UI behavior and contract data. **They do not
compile the Rust code or prove actual native IPC works.**
When the owner has a Windows Rust/Tauri toolchain, run the
Rust unit tests and open the actual window.

Official references:
- https://v2.tauri.app/develop/calling-rust/
- https://v2.tauri.app/security/capabilities/
- https://v2.tauri.app/security/csp/
- https://v2.tauri.app/start/prerequisites/


## Stage 2 synthetic finance read adapter

Two additional restricted read-only native commands expose a limited
finance contract from the **same synthetic fixture**:

- get_finance_overview_preview: MoneyState-like fields and totals.
- get_finance_transactions_preview: at most ten synthetic
  transaction projections (id, kind, amount).

Select **Read finance IPC adapter** in the experiment window.
Expected synthetic opening balance Rp1,000,000, net change +Rp375,000,
and estimated balance Rp1,375,000. This is NOT a real-life ledger
balance calculation. Current balance anchoring and the full finance
engine remain exclusively in the original Rust backend.

Repeatable static tests:

    node --check ui/main.js
    node tests/ui.test.mjs
    python3 tests/contract.test.py

The Node suite now covers nine UI behavior cases including invalid
responses and an intentionally oversized list. These tests do
not compile or launch the native Tauri shell.

See docs/STAGE_2_FINANCE_IPC_ADAPTER.md and
docs/STAGE_2_OWNER_VALIDATION_CHECKLIST.md in the repository.


## Finance-core shared with Axum on experimental branch

The synthetic finance preview and the existing Axum dashboard now
use the pure dependency crates/finance-core for MoneyState/Totals
and saturating balance calculations. Each maintains its own SQLite
adapter. No production personal DB connection or HTTP bridge was added.

The backend SQL containing current-mode anchor date and ID rules
remains unchanged. No actual Rust build was possible in this
sandbox; validate the native shared crate and both consumers when
the owner's Windows toolchain is available.

See docs/STAGE_2_SHARED_FINANCE_CORE.md and owner validation F1–F8.
