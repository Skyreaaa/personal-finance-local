# Pennyglide — Stage 2: native desktop IPC foundation

## What Stage 2 covers

The existing desktop release-readiness roadmap recommends a tiny
isolated Tauri proof of concept before any migration of the production
React/Vite and Axum application. This document tracks the experiment
created on the private branch feat/pennyglide-tauri-ipc-poc.

The proof of concept deliberately does not change the main app.
It bundles a separate local HTML/JS screen and reads a small synthetic
SQLite database over one Tauri/Rust command, without HTTP.

### Module boundary

- Frontend: experiments/tauri-ipc-poc/ui
- Native shell: experiments/tauri-ipc-poc/src-tauri
- Only exposed command: get_demo_snapshot
- State: fixed OS application-local SQLite filename, never user-selected
- Query: read-only connection; no SQL parameters or arbitrary path input
- IPC access: main-window label check in command, local-only bundled UI
- Tauri capabilities: main-only core commands, no privileged plugins
- Network: no explicit HTTP calls, no Node/Vite dev proxy
- Finance values: three deterministic synthetic transactions, not the
  live Pennyglide schema or any real user bank or investment data
- Identity: disposable non-production app identifier

This tests the architectural boundary, **not** a migration of all
features. To serve real data later, the main Rust finance logic would
first need an independently tested data-service abstraction and
permission model. Do not copy entire Axum handlers into Tauri commands.

## Why native IPC instead of reusing the Vite proxy

Pennyglide currently uses a Node Vite proxy that inserts a rotating
local API token. This mechanism is not available when the frontend is
packed as a native WebView. An embedded HTTP backend would preserve
some code but introduces lifecycle, port, same-user and OS-security
risks. Native Tauri commands allow a smaller, typed, app-scoped
interface and no exposed listening port.

Security limitation: custom Tauri commands registered with
invoke_handler are accessible to every application window unless
explicitly restricted. This PoC uses a command-level label guard.
A future production system requires a more comprehensive origin,
window/capability and OS-user security design.

## Stage 1 carry-over (explicit owner decision)

The owner will perform Windows clean-install, actual Gmail OAuth
and personal-account validation later on their own laptop.
These are still **PENDING**, not waived or passed.
The original private branch runbook records this deferral.

## Findings/blockers inherited from Stage 1

The latest RustSec check found seven advisories in legacy backend
dependencies: one in libsqlite3-sys via rusqlite and six in zip via
rust_xlsxwriter, plus two unmaintained warnings. Public release is
blocked until those are remediated and audited.

This experimental project uses its own modern rusqlite dependency
and is not wired into the vulnerable production application.
That does not mean the full desktop product has been secured.

## Quality gate and next decision

1. Local JavaScript syntax check PASSED.
2. Node-based UI behavior checks PASSED (4/4: no Tauri, native
   success simulation, unexpected source and rejected IPC).
3. Python contract test PASSED: the exact SQL fixture embedded in
   Rust initializes and produces a 1,375,000 IDR synthetic balance.
4. Tauri config validated successfully against the OFFICIAL online
   Tauri v2 JSON schema (2026-11-17). Local static checks also verified
   only main-window capabilities and no FS/shell/network plugins.
5. Rustfmt/cargo and native Tauri build are UNTESTED because this
   experimental sandbox has no Rust toolchain installed.
6. Actual Tauri WebView2 IPC remains PENDING until the owner tests
   on an authorized Windows system.
3. On Windows later: test read-only IPC, synthetic balance, errors,
   fixed data location and file ACLs; confirm normal browser does
   not have native IPC.
4. After the PoC passes on Windows, explicitly approve the target IPC
   API/capability model and storage layout. Only then plan a gradual
   integration into Pennyglide, with user-facing behavior unchanged.
5. Preserve current integrations, investment opt-in controls and
   migration/backup safeguards throughout any future integration.

No app was published, no Windows installer was produced, no account
credentials were requested and no personal financial records accessed.


## Stage 2 next increment — finance read-only adapter

The isolated PoC now also defines two additional native IPC commands
for **synthetic-only** finance overview and up to 10 transactions:
get_finance_overview_preview and get_finance_transactions_preview.
Their response fields deliberately mirror a subset of the existing
Pennyglide MoneyState/Totals/Transaction types. They never accept a
user-provided database path or arbitrary SQL.

The production money_state logic has materially different opening
and current-balance anchor rules, so it has **not** been copied.
A future extraction into one shared finance-core service is proposed
but not implemented or approved yet. No production finance screen,
API, database migration, Gmail, Investments or account code changed.

See [Finance IPC Adapter Contract](STAGE_2_FINANCE_IPC_ADAPTER.md)
and [Owner Manual Validation Checklist](STAGE_2_OWNER_VALIDATION_CHECKLIST.md).
The latter explicitly marks Windows, Gmail OAuth, native WebView,
backup/restore and release/security validation as PENDING.

Node-based UI simulator: 9/9 mock/synthetic behavior cases passed.
Python sqlite3/static contract checks passed on the canonical source
types. Native Rust compilation and Windows IPC remain unverified.
