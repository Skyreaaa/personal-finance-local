# Pennyglide — Owner validation checklist (deferred device tests)

Date prepared: 2026-11-17
Scope: Stage 2 isolated Tauri finance IPC proof of concept, plus the
outstanding Stage 1 real-device verification gates.
**Status: PENDING OWNER TESTING.** None of the steps below have been
performed on the user's Windows device or authorized Gmail account.

## Rules before starting

- Use an **authorized Windows 11 test account/VM** and a clean clone of
  the private repository. Keep your real Pennyglide data directory intact.
- Work on branch feat/pennyglide-tauri-ipc-poc for the native experiment.
  Do not merge it to main or into the personal-finance backend.
- The Tauri PoC should only create a file named
  pennyglide-ipc-poc-synthetic-only.sqlite3 inside its own local-app
  data directory. Do NOT copy personal SQLite files into this PoC.
- Never include Gmail authorization codes, access/refresh tokens, bank
  email bodies, real bank balances or participant identities in logs,
  screenshots, issue reports or the repository.
- Record observed PASS/FAIL/BLOCKED after each actual test. A code
  compile, simulation or theoretical inspection is not a Windows PASS.
- Save a sanitized backup of any existing app data before testing the
  main Pennyglide application; restore only into a NEW file path.
- No publication, app signing or real Gmail consent is necessary for
  the synthetic proof of concept.

## P. Asset-price API key and licensed IDX EOD — all PENDING

This is the entry point for returning to the postponed Windows work.
Pennyglide's existing backend implements daily end-of-day closing
prices only, not real-time quotes. Exact backend source:
backend-rust/src/investment_market.rs; policy:
docs/INVESTMENTS_MARKET_DATA.md.

- [ ] P1. Open the vendor account dashboard at
      https://dashboard.api.co.id/profile/credentials . Obtain the
      account's private API key. Do NOT paste the key into ChatGPT,
      a screenshot, logs, source code, SQLite, or GitHub.
- [ ] P2. Confirm the vendor's written rights for the exact personal
      use: display, cached historical close, portfolio valuation,
      and Excel export. A free/working API key does NOT alone
      authorize these uses or establish IDX redistribution rights.
      If unsure, leave EOD disabled and keep manual prices.
- [ ] P3. On an authorized Windows terminal, after selecting the
      existing application branch and safely saving any local edits:

          git switch feat/pennyglide-gmail-oauth
          cd backend-rust

      In the SAME PowerShell process that will run cargo run,
      enter the key invisibly, not in PowerShell command history:

          $secret = Read-Host 'api.co.id private API key' -AsSecureString
          $env:PENNYGLIDE_EOD_API_CO_ID_KEY = [System.Net.NetworkCredential]::new('', $secret).Password
          Remove-Variable secret
          $env:PENNYGLIDE_EOD_AUTO_REFRESH = 'false'

      Set the following ONLY IF P2 is confirmed and permitted:

          $env:PENNYGLIDE_EOD_LICENSE_CONFIRMED = 'true'

      Otherwise leave it 'false' or unset. Restart the Rust backend
      with cargo run in the SAME PowerShell session. Environment
      variables are process-scoped; restarting the terminal removes
      them. Never persist secrets in the repository or frontend.
- [ ] P4. In a separate terminal start the frontend with the existing
      locked pnpm dependencies and dev script. Open
      http://127.0.0.1:9999 . Choose a personal test workspace,
      enable Investments under Workspace modules, then select a
      supported broker/held ticker using SANITIZED test data.
      Expected: Investments defaults OFF until explicitly enabled;
      when there is no key/rights the EOD status stays manual-only.
- [ ] P5. With vendor entitlement confirmed, first test only an
      on-demand EOD refresh for an existing held IDX ticker.
      Expected: status indicates provider configured, and a response
      passes the app's strict daily-close schema validation. Verify
      ticker, date, integer IDR closing price and EOD source label
      against the vendor's own documentation. Unsupported schema,
      stale data, missing entitlement, or rate limits MUST NOT
      overwrite a manual quote or any trade.
- [ ] P6. Only after P5 passes, choose whether to turn on
      PENNYGLIDE_EOD_AUTO_REFRESH=true in the backend's local
      environment and restart Rust. Expected: scheduled polling
      occurs only on weekdays 07:00–22:00 WIB, never more than
      twice per ticker/day, subject to a 60-minute cooldown and
      400-request monthly global cap. It catches up after device
      restart, uses the most recent completed session, never
      incorrectly claims real-time quotes, and stops if Investments
      is switched OFF.
- [ ] P7. Verify no key appears in frontend network payloads or
      JS assets, backups, Excel exports, screenshots or logs. If a
      key is exposed, revoke/rotate it in the vendor dashboard.
- [ ] P8. Capture redacted test evidence, quota cost and vendor terms
      status. If vendor rights cannot be confirmed, record BLOCKED
      and keep manual prices. Avoid paying for higher subscription
      tiers solely to make a non-critical alpha feature test pass.

Device connection status at planning time: Windows desktop agent
returned HTTP 429, so P1–P8 have NOT been performed. The assistant
has inspected source and official vendor documentation only.

## A. Windows native Tauri prerequisites — all PENDING

- [ ] A1. In Windows 11, verify Rust stable MSVC, Windows C++ Build
      Tools and WebView2 are installed. Expected: current versions are
      reported; no missing WebView/VC++ startup errors.
- [ ] A2. From the private clone run:

          git switch feat/pennyglide-tauri-ipc-poc
          cd experiments\tauri-ipc-poc\src-tauri
          cargo test

      Expected: the existing synthetic store tests AND the new finance
      adapter tests pass. Record any dependency/API compilation error.
      There is no claim of a previous successful native build.
- [ ] A3. Install the Tauri 2 CLI using the official Tauri documentation.
      From experiments\tauri-ipc-poc run:

          cargo tauri dev

      Expected: one experiment window opens; no production Pennyglide
      application/finance background service is started.
- [ ] A4. Confirm it works offline after the toolchains/dependencies
      have been installed. Expected: static assets and synthetic SQL
      remain available with the internet disconnected.
- [ ] A5. Repeat the test at normal and narrow window widths; inspect
      focus visibility, keyboard access, loading, error and dark-mode
      states. Expected: no clipped controls or unreadable information.

## B. Native Rust IPC finance contract — all PENDING

- [ ] B1. In the native window, select **Read via Rust IPC**.
      Expected: balance Rp1,375,000; income Rp500,000; expense
      Rp125,000; count 3; no HTTP backend required.
- [ ] B2. Select **Read finance IPC adapter**.
      Expected: opening balance Rp1,000,000; estimated balance
      Rp1,375,000; net change Rp375,000; balance mode
      'opening · synthetic' and exactly three synthetic records.
- [ ] B3. Open the bundled UI file directly in a standard browser.
      Expected: 'Unavailable' for both controls; no fake financial
      result and no working native IPC.
- [ ] B4. With an intentionally damaged COPY of the synthetic fixture
      in a disposable test app-data directory, verify the command
      fails without showing existing user data. Restore/replace only
      the disposable test fixture afterwards.
- [ ] B5. Place an unrelated throwaway test file at the experiment's
      expected synthetic filename in an isolated test account before
      launching. Expected: app refuses it, never overwrites or deletes
      it. Never use a real finance database for this test.
- [ ] B6. Check there is no Tauri HTTP endpoint exposed by the PoC.
      Expected: it uses native IPC; no extra Axum listener or Vite
      proxy is spawned by the experiment itself.
- [ ] B7. Close and reopen the native window. Expected: app reuses
      the existing synthetic-marked fixture and shows the same
      results without creating a new real-money workspace.
- [ ] B8. Inspect Windows file permissions on the experiment-specific
      local app data directory. Expected: ordinary unprivileged
      accounts cannot silently edit another user's data; report
      any ACL weakness. This is not yet proof of production security.

## C. Main Pennyglide Windows regression — all PENDING

Perform only against sanitized data on the existing app feature branch,
NOT the Tauri synthetic PoC.

- [ ] C1. Clean Windows checkout and locked Rust/React build and tests.
- [ ] C2. Local API access: requests without per-process token return
      401; foreign origin returns 403; local frontend proxy works.
- [ ] C3. SQLite schema v1-to-v2 migration creates a private
      pre-upgrade snapshot; existing transactions and balances match.
- [ ] C4. Download and verify consistent backup; restore only to a
      new path; overwriting existing databases is refused.
- [ ] C5. Compare opening/current balance anchor rules for older
      backfilled expenses and same-day new transactions. Expected:
      no double subtraction or changed figures after migration.
- [ ] C6. Investments remains OFF by default, hides routes/exports,
      restores prior synthetic investor records after OFF -> ON.
- [ ] C7. Verify Excel exports and preserved financial figures
      against the original Rust backend with sanitized fixtures.
- [ ] C8. Confirm Windows keyring/SQLite directory ACLs and
      application close/restart/sleep-resume behavior.

## D. Gmail OAuth and offline catch-up — user-authorized ONLY, PENDING

No Google consent or real mailbox scan is performed by the assistant
while the owner postpones testing.

- [ ] D1. Configure a Google OAuth test client locally using the
      existing setup guide; do not upload credentials to GitHub.
- [ ] D2. Open consent yourself and confirm the requested permission
      is Gmail read-only, not send/modify/delete.
- [ ] D3. Check the exact localhost callback, random state and
      PKCE S256 challenge; wrong-state callback is rejected without
      cancelling a valid login; callback replay fails.
- [ ] D4. Verify reconnect and revoked token handling without losing
      previously approved finance transactions.
- [ ] D5. After stopping the local server for a test period, restart
      and check eligible bank-notification history is scanned into
      **pending review**, never automatically posted as expenses.
- [ ] D6. With synthetic/sanitized test emails, exceed the 500-ID
      page limit; windows must split/resume, deduplicate IDs, survive
      restart, and advance the checkpoint only after full coverage.
- [ ] D7. Test the high-density blocked interval and >365-day
      coverage warnings. Reconcile with official bank statements.
- [ ] D8. Verify disconnect/revoke clears credentials as designed;
      redact logs, email addresses, subjects and tokens.

## E. Security and release blockers — all PENDING

- [ ] E1. Address seven RustSec advisories in the production Rust
      lockfile (libsqlite3-sys and zip). Validate full financial
      regression tests and XLSX export after updates.
- [ ] E2. Re-run cargo-audit, pnpm audit and Git secret-history
      review on the intended release commit. Do not suppress alerts.
- [ ] E3. Confirm a signed Windows installer and secure update channel
      only after the IPC architecture has been explicitly approved.
- [ ] E4. Document single-instance DB locking, data-directory ACLs,
      failure recovery and rollback against real Windows behavior.
- [ ] E5. Review OAuth restricted-scope verification, privacy terms,
      software licenses and IDX EOD market-data rights before release.
- [ ] E6. Validate all main UI flows, Investments opt-in and finance
      exports after the future IPC migration, before any public beta.

## F. Shared finance-core extraction — all PENDING native tests

Run these after the owner's Windows toolchain is ready. The static
sandbox scripts below have been run, but Rust compilation has NOT.

- [ ] F1. Verify the shared crate builds and six Rust unit tests pass:

          cd crates\finance-core
          cargo test

      Expected: the shared pure balance/totals code compiles, including
      saturation and goal reservation edge cases; no SQLite or Gmail
      dependency is introduced into the core crate.
- [ ] F2. Verify the main Rust backend continues using the pinned
      lockfile with the new LOCAL path dependency:

          cd backend-rust
          cargo test --locked

      Expected: every existing backend regression test passes,
      including anchored current-balance calculations and
      database migration. Check Cargo.lock is not unexpectedly
      rewritten to new vulnerable third-party versions.
- [ ] F3. Verify the Tauri experiment compiles with its own newer
      SQLite adapter and the shared finance-core:

          cd experiments\tauri-ipc-poc\src-tauri
          cargo test

      Expected: both original synthetic fixture tests and
      synthetic finance overview/transaction tests pass.
- [ ] F4. Using sanitized copied data in an isolated backend:
      capture old /api/dashboard balance/totals JSON before and
      after the shared-core change. Test opening, current
      (anchor_date and anchor_id), older Gmail backfilled rows,
      same-day new rows, goal reservations and negative balance.
      Expected: JSON fields and computed rupiah values are identical.
- [ ] F5. Verify other original workflows (transactions,
      categorization, reports/XLSX, goals, Investments OFF/ON)
      after activating the new backend build. Expected: no
      unexpected differences and no data-loss regression.
- [ ] F6. Confirm Tauri's new finance preview commands remain
      synthetic-only, cannot accept caller-controlled SQL/DB
      filenames, and never open an actual Pennyglide database.
      Expected: all three Tauri commands are main-window-only,
      failed fixture marker causes safe refusal.
- [ ] F7. If a Cargo.lock mismatch is detected, STOP and
      reconcile the lockfile using Cargo on the test branch.
      Do not replace it by broadly upgrading all dependencies
      while the seven RustSec production advisories remain open.
- [ ] F8. Only after F1–F7 are verified and explicitly approved,
      consider extracting SQL selection logic to finance-core.
      Expected: anchored balances remain backward compatible.

## Recording results

| ID | Status | Date | Evidence (redacted) | Notes or blocker |
| --- | --- | --- | --- | --- |
| P1–P8 | PENDING | — | — | EOD key, rights, on-demand refresh, auto catch-up |
| A1–A5 | PENDING | — | — | Windows toolchain and native run |
| B1–B8 | PENDING | — | — | Tauri actual IPC, fixture, ACL |
| C1–C8 | PENDING | — | — | Main application on Windows |
| D1–D8 | PENDING | — | — | User-approved Gmail consent |
| E1–E6 | PENDING | — | — | RustSec/remediation/release |
| F1–F8 | PENDING | — | — | Shared Rust core, Axum parity and Tauri tests |

After each successful real test, replace PENDING with PASS; record a
FAIL with a reproducible sanitized log if needed. Avoid broad PASS
claims for groups until each individual check has been exercised.

## Already tested without the owner's device

The Stage 2 experiment's Node UI simulator and the Python
SQLite/finance-contract checker are local static/synthetic tests.
They are NOT interchangeable with the deferred Windows,
real Gmail OAuth or actual WebView IPC validation.

Additional original context is preserved in:
- docs/WINDOWS_VALIDATION_RUNBOOK.md
- docs/TAURI_RELEASE_READINESS.md
- docs/RUSTSEC_OAUTH_WINDOWS_VALIDATION_2026-11-17.md
