# Pennyglide — Local-first Personal Finance

> **MVP prototype with real local CRUD functionality.** A responsive React/TypeScript UI paired with an experimental local Rust Axum/SQLite backend (Python fallback retained). No Codex API key, external AI API, bank API, or cloud server required. All sample financial data is **fictional/demo**.

**Figma design:** https://www.figma.com/design/MzDq8rYFLNJx4vaTOIYTJB


## Gmail Mandiri import (opt-in, local only)

Pennyglide can use Google OAuth for a local Web Application client to scan potential Mandiri notification emails and
queue structured transaction candidates. It does not link to a bank account; candidate
emails do not affect cash flow until you confirm them.

Setup guide: [GMAIL_SETUP.md](docs/GMAIL_SETUP.md).

**Security:** Gmail grants broad read-only mailbox access despite Pennyglide sender filters.
The app does not store full email bodies; refresh tokens use Windows Credential Manager.
Never commit or share your OAuth JSON, secrets or personal banking emails.

## Local port map (9000–9999)

- Frontend Vite dev and preview: **http://127.0.0.1:9999**.
- Rust API (or optional Python fallback): **http://127.0.0.1:9998**.
- Vite proxies /api requests from port 9999 to port 9998. No other app port is required.

## Rust backend trial (new default for this version)

Rust might reduce backend overhead, but the benefit is unproven for this personal application. The existing Python backend remains as fallback, not deleted.

Prerequisites: Rust stable via rustup, Node.js 20.19+ or 22.12+ and npm.

Open PowerShell, in the cloned repository:

~~~powershell
cd backend-rust
cargo run
~~~

In a SECOND terminal, from the repository root:

~~~powershell
cd frontend
npm install
npm run dev
~~~

Open http://127.0.0.1:9999 . The Rust API serves only http://127.0.0.1:9998 and stores SQLite in backend-rust/data/pennyglide.sqlite3 . Do not start both Python and Rust backends on port 9998 at the same time.

You can test Rust locally with:

~~~powershell
cd backend-rust
cargo fmt --check
cargo test
~~~

Validation: the current Rust backend and React frontend passed automated unit/build tests and a synthetic local HTTP end-to-end check of Investments and Excel exports. Real account integration, OAuth consent on your own device and interactive browser/mobile QA still require local verification. The original Python backend below remains a fallback for older functionality, not the Investments ledger.

### Design-to-code changes

- Original Pennyglide logo, navigation icons and lightweight Figma material SVGs are local assets under frontend/public/figma . No expiring Figma URLs at runtime.
- Figma-matched desktop Overview, Transactions, Purchase simulator, Savings goals and Reports; interactive cards, drawers and theme wave transition.
- iPhone 15 Plus hierarchy: spendable balance, financial wellness and review pulse, monthly spending, savings goal, and bottom tabs.
- SVG noise exports measured at over 1MB were omitted; a compact original card-grain export is reused for performance.
- Gmail OAuth is implemented in the Rust feature branch, but live mailbox sync still requires your own Google Web Application OAuth client and explicit Gmail consent. The original sample data remains demo-only.


## What works now

- Responsive dashboard for a 1920×1080 desktop and iPhone 15 Plus class viewport, with light/dark themes and a wave-reveal transition (Chromium View Transitions API; graceful fallback elsewhere).
- Dashboard cards are clickable, with detail drawers. Tabs have page/card entrance transitions and respect `prefers-reduced-motion`.
- Transaction ledger: method (QRIS/Transfer/Debit) separate from spending category, editable category, and merchant rules learned from corrections.
- Savings goals with **virtual allocation**. Allocation does not affect your actual bank account or recorded balance; it reduces money available to spend in the app. Duplicate allocations are recorded as separate events.
- Balance baseline: opening balance plus recorded income minus expenses, with virtual goal allocations removed from spendable money. Manual current-balance reconciliation resets the checkpoint to avoid double-counting historical transactions.
- Purchase simulator: conservative/realistic/optimistic projections based on locally recorded income/expenses.
- Reports, internal financial wellness estimate (not a credit score), and real streak count based on recorded goal allocations.
- Investments: selected Indonesian brokerage (default Ajaib), participant aliases, virtual capital ledger, exact buy/sell lot allocations, per-investor weighted-average cost basis and P/L, manually dated stock quotes (not live).
- Investments corrections: latest-active trade or cash reversal with required reason, original record preserved, virtual balances recomputed and an audit worksheet in Excel; manual quotes keep a revision history.
- Market data status: manual only. Automatic IDX/Ajaib live, delayed or EOD quotes require a licensed provider. See [INVESTMENTS_MARKET_DATA.md](docs/INVESTMENTS_MARKET_DATA.md).
- Formal-style **Excel XLSX downloads** from Reports: separate personal finance workbook (5 sheets) and internal pooled investment report (9 sheets, including correction audit); neither is audited nor an official statement. See [INVESTMENTS_LEDGER.md](docs/INVESTMENTS_LEDGER.md).
- Conservative **local sample-notification parser** and deduplication API, for testing using fictional email strings.

## NOT built or verified yet

- End-to-end sign-in with your real Google account and coverage of real Mandiri email formats are **not yet verified**. Rust has OAuth endpoints, three-minute polling, conservative candidate parsing and review; no bank account API is connected.
- iOS-native application or App Store build. iPhone layout is a responsive web app.
- Financial advice, accurate credit scoring, production access control, or guaranteed coverage of all banking transactions.
- Live IDX/Ajaib quotes, brokerage login, real-money transfers, trading orders, third-party legal custody, dividends, corporate actions, broker-statement reconciliation and unrestricted retroactive editing of investment allocations. These require additional design, licensing or independent broker/compliance verification.

## Prerequisites

- Python **3.11+** for the fallback, Node.js **20.19+ or 22.12+**, npm
- Internet once when installing packages locally via `pip` / `npm`

## Legacy Python backend (optional fallback) — Windows PowerShell

Open two terminal windows in your cloned repository.

**Terminal A — backend**

```powershell
cd backend
py -3 -m venv .venv
.\.venv\Scripts\Activate.ps1
pip install -r requirements.txt
python -m uvicorn app.main:app --host 127.0.0.1 --port 9998 --reload
```

If PowerShell blocks venv activation, run `Set-ExecutionPolicy -Scope Process Bypass` in that terminal, then activate again. Or call `.\.venv\Scripts\python.exe` directly without activation.

**Terminal B — frontend**

```powershell
cd frontend
npm install
npm run dev
```

Open **http://127.0.0.1:9999** in your browser. The SQLite database is created automatically under `backend/data/` when you start the API. **Keep both terminals open**.

## Legacy Python backend — macOS / Linux

```bash
cd backend
python3 -m venv .venv
source .venv/bin/activate
pip install -r requirements.txt
uvicorn app.main:app --host 127.0.0.1 --port 9998 --reload
```

In a separate terminal:

```bash
cd frontend
npm install
npm run dev
```

## API documentation & tests

- Python fallback API docs only: http://127.0.0.1:9998/docs (Rust does not expose /docs)
- Health check: http://127.0.0.1:9998/api/health

To run Python API tests:

```bash
cd backend
pip install -r requirements-dev.txt
python -m pytest -q
```

To build the frontend locally after npm install:

```bash
cd frontend
npm run build
```

### Try the sample email parser without Gmail credentials

POST to `http://127.0.0.1:9998/api/notifications/demo` (you can use `/docs`) with:

```json
{
  "source_id": "fictional-message-001",
  "subject": "Mandiri: Transaksi QRIS berhasil",
  "body": "Merchant: Kopi Tuku\nPembayaran QRIS Rp 42.000"
}
```

This is a **fictional test notification**, not a verified Mandiri email template. Duplicate `source_id` returns HTTP 409.

## Data handling / security

The API should remain bound to `127.0.0.1`, not `0.0.0.0`; there is **no authentication** because this MVP is designed for one user on their own machine. Avoid exposing its port to your LAN or the internet. Do not commit bank statements, passwords, OAuth client secrets, or token files. `.gitignore` excludes the local SQLite file and environment secrets.

To reset Python demo data: stop Python, delete `backend/data/pennyglide.sqlite3`, then restart the API. Local changes will be deleted.

### Gmail integration

The Rust feature branch uses Google OAuth read-only access with a Web Application client and a loopback callback registered as http://127.0.0.1:9998. It filters by verified Mandiri sender, polls every ~3 minutes while running, deduplicates Gmail message IDs, and marks ambiguous messages for review. Gmail API/OAuth requires internet and a Google Cloud OAuth client but **not** any Codex/OpenAI key. The integration is opt-in; it remains disconnected until Google consent is granted and a verified sender filter is configured. See `docs/GMAIL_SETUP.md` for local setup.

## Private Alpha hardening

The Rust API is intentionally loopback-only and now rejects untrusted
browser Host/Origin requests. This guard is **not authentication**;
do not expose the backend over a public tunnel. The personal workspace
offers a consistent, plaintext SQLite backup in Reports and a safe
restore-to-a-new-file CLI workflow. See
[Private Alpha Hardening](docs/PRIVATE_ALPHA_HARDENING.md) for tests,
backup instructions and public-release blockers.


## Optional Investments module

Investments is **OFF by default**. From **Workspace modules** in the
desktop sidebar or mobile More menu, a personal-workspace user can explicitly
enable or disable portfolio tracking. When disabled, Investments disappears
from navigation, the separate investment Excel export is hidden, investment
API endpoints return HTTP 409, and the optional EOD poller stops.
**All previous investment records remain stored** and are available after
re-enabling. No actual brokerage connection or money transfer is implied.
See [Investments Ledger](docs/INVESTMENTS_LEDGER.md).

## Release-readiness audit (private alpha)

The application is NOT yet ready for public SaaS or Windows distribution.
An audit of all 26 currently reachable commits across three private branches
scanned 197 historical file versions and found only example OAuth placeholders
among high-confidence secret patterns. The frontend package audit reported
no vulnerabilities, but GitHub Dependabot alerts are disabled.
The official RustSec audit identified **7 security advisories** across
libsqlite3-sys and zip, plus two unmaintained warnings. These issues
must be addressed before a public release; see
[RustSec and OAuth/Windows Validation](docs/RUSTSEC_OAUTH_WINDOWS_VALIDATION_2026-11-17.md). A clean Linux frozen pnpm installation and React build now pass after
approving only the required esbuild lifecycle script. Windows remains
untested. A manual-only GitHub Actions workflow defines
locked Rust/React tests, package advisory checks and a Windows smoke build
without automatically consuming private Actions minutes.

See [Security Review](docs/SECURITY_REVIEW_PRIVATE_ALPHA_2026-11.md),
[Tauri Release Readiness](docs/TAURI_RELEASE_READINESS.md) and
[Windows Validation Runbook](docs/WINDOWS_VALIDATION_RUNBOOK.md).

## Offline Gmail catch-up and local security (Private Alpha)

Pennyglide can be turned off with the laptop. When the Rust API restarts
and the user's Gmail consent and sender allowlist are still valid, a
read-only catch-up checks notification emails since the last fully
completed scan. Recognized transactions remain **pending for manual
approval**; no real bank transfers are executed. The initial/first-upgrade
scan covers 90 days, and later downtime catch-up supports at most 365 days.
The new SQLite schema v2 backfill splits overloaded 500-message listings
into durable shorter time windows and resumes across server restarts. A
blocked unsplittable interval is flagged instead of marking the Gmail
history complete. See
[Gmail Offline Catch-Up](docs/GMAIL_OFFLINE_CATCHUP.md).

Sensitive API routes now require a per-start local Rust token injected by
the **Node Vite development proxy**, not browser JavaScript. Direct calls
without the local credential return 401; this is not security isolation
against untrusted code running as the same OS user. SQLite startup now
uses a version 1 baseline and makes a verified private pre-upgrade backup
of unversioned existing Rust databases before atomic schema initialization.
See [Local Security and Migrations](docs/LOCAL_SECURITY_AND_MIGRATIONS.md).
The repository remains private; public SaaS and desktop security checks
are incomplete.
