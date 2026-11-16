# Pennyglide — Local-first Personal Finance

> **MVP prototype with real local CRUD functionality.** A React desktop/mobile-friendly UI backed by Python FastAPI and SQLite. No Codex API key, external AI API, bank API, or cloud server required. All sample financial data is **fictional/demo**.

**Figma design:** https://www.figma.com/design/MzDq8rYFLNJx4vaTOIYTJB

## What works now

- Responsive dashboard for a 1920×1080 desktop and iPhone 15 Plus class viewport, with light/dark themes and a wave-reveal transition (Chromium View Transitions API; graceful fallback elsewhere).
- Dashboard cards are clickable, with detail drawers. Tabs have page/card entrance transitions and respect `prefers-reduced-motion`.
- Transaction ledger: method (QRIS/Transfer/Debit) separate from spending category, editable category, and merchant rules learned from corrections.
- Savings goals with **virtual allocation**. Allocation does not affect your actual bank account or recorded balance; it reduces money available to spend in the app. Duplicate allocations are recorded as separate events.
- Balance reconciliation: update the last checked bank balance manually and flag uncovered goal allocations.
- Purchase simulator: conservative/realistic/optimistic projections based on locally recorded income/expenses.
- Reports, internal financial wellness estimate (not a credit score), and real streak count based on recorded goal allocations.
- Conservative **local sample-notification parser** and deduplication API, for testing using fictional email strings.

## NOT built or verified yet

- Gmail OAuth sign-in, background three-minute polling, live notification fetching, or comprehensive Livin' by Mandiri email parsing. The UI explicitly says **Demo / Not connected**. No live bank data is accessed.
- iOS-native application or App Store build. iPhone layout is a responsive web app.
- Financial advice, accurate credit scoring, production access control, or guaranteed coverage of all banking transactions.

## Prerequisites

- Python **3.11+**, Node.js **20.19+ or 22.12+**, npm
- Internet once when installing packages locally via `pip` / `npm`

## Run on Windows (PowerShell)

Open two terminal windows in your cloned repository.

**Terminal A — backend**

```powershell
cd backend
py -3 -m venv .venv
.\.venv\Scripts\Activate.ps1
pip install -r requirements.txt
python -m uvicorn app.main:app --host 127.0.0.1 --port 8000 --reload
```

If PowerShell blocks venv activation, run `Set-ExecutionPolicy -Scope Process Bypass` in that terminal, then activate again. Or call `.\.venv\Scripts\python.exe` directly without activation.

**Terminal B — frontend**

```powershell
cd frontend
npm install
npm run dev
```

Open **http://127.0.0.1:5173** in your browser. The SQLite database is created automatically under `backend/data/` when you start the API. **Keep both terminals open**.

## Run on macOS / Linux

```bash
cd backend
python3 -m venv .venv
source .venv/bin/activate
pip install -r requirements.txt
uvicorn app.main:app --host 127.0.0.1 --port 8000 --reload
```

In a separate terminal:

```bash
cd frontend
npm install
npm run dev
```

## API documentation & tests

- Interactive API: http://127.0.0.1:8000/docs
- Health check: http://127.0.0.1:8000/api/health

To run Python API tests:

```bash
cd backend
pip install -r requirements-dev.txt
python -m pytest -q
```

To build the frontend:

```bash
cd frontend
npm run build
```

### Try the sample email parser without Gmail credentials

POST to `http://127.0.0.1:8000/api/notifications/demo` (you can use `/docs`) with:

```json
{
  "source_id": "fictional-message-001",
  "subject": "Transaksi QRIS berhasil",
  "body": "Merchant: Kopi Tuku\nPembayaran QRIS Rp 42.000"
}
```

This is a **fictional test notification**, not a verified Mandiri email template. Duplicate `source_id` returns HTTP 409.

## Data handling / security

The API should remain bound to `127.0.0.1`, not `0.0.0.0`; there is **no authentication** because this MVP is designed for one user on their own machine. Avoid exposing its port to your LAN or the internet. Do not commit bank statements, passwords, OAuth client secrets, or token files. `.gitignore` excludes the local SQLite file and environment secrets.

To reset demo data: stop the API, delete `backend/data/pennyglide.sqlite3`, then restart the API. Local changes will be deleted.

### Planned Gmail integration

A later iteration can use Google OAuth desktop flow with Gmail read-only scope, filter by **verified** Mandiri sender and message format, poll every ~3 minutes when the application is running, deduplicate Gmail message IDs, and mark ambiguous messages for review. Gmail API/OAuth requires internet and a Google Cloud OAuth client but **not** any Codex/OpenAI key. This is deliberately **not** enabled in this MVP. See `docs/ARCHITECTURE.md` for the rollout checklist.
