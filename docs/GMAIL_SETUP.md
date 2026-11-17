
# Pennyglide — Gmail read-only integration (Windows local)

This feature requires your direct Google consent. It cannot silently access Gmail through
ChatGPT, and it never asks for a Gmail password or Codex/OpenAI API key.

## 1. Create a Google Cloud Web Application OAuth client for the local Rust server

1. Open https://console.cloud.google.com/ and create/select a Google Cloud project.
2. Enable Gmail API under APIs & Services / Library.
3. In Google Auth Platform, complete Branding, Audience, Data Access.
   - Select External, Testing for a personal Gmail account.
   - Add your own Gmail address under Audience / Test users.
   - Choose the Gmail read-only scope.
4. In Clients, create a new OAuth client with type Web application.
5. Under Authorized redirect URIs, add the exact URL:
   http://127.0.0.1:9998
   The scheme, host, port, path and trailing slash must match. Do not add a trailing slash.
   Authorized JavaScript origins are not required for this server-side OAuth flow.
6. Download the new Web client JSON and place it locally at:
   E:\Pennyslide\backend-rust\config\google-oauth-client.json
   Never upload or paste this JSON to GitHub or a chat.
The JSON should contain a top-level web object. The Rust loader still accepts
installed for compatibility; for the local server, use a Web application client
with its redirect URI configured in Google Cloud. Restart Rust after replacing
the JSON file. If Google still reports redirect_uri_mismatch, inspect the exact
redirect_uri from error details and compare with the Authorized redirect URI
for the same client ID. Google may take several minutes to propagate changes.

Important: Gmail read-only is a broad sensitive/restricted scope. Although queries are
restricted to specific bank senders, OAuth authorizes reading Gmail messages more broadly.
External + Testing refresh tokens generally expire after seven days, regardless of
whether notifications arrive. Google—not Pennyglide—controls token expiry and revocation.
For long-running personal use, evaluate moving the OAuth app to the In production
publishing status in Google Auth Platform > Audience, following applicable Google
verification, restricted-scope and publishing requirements. Production removes
the Testing-specific seven-day expiry limit, but tokens can STILL be revoked,
invalidated by account/password changes, usage limits or other policies. No code
can promise a refresh token will never expire.

Rust already automatically refreshes short-lived access tokens while a valid
refresh token exists. Token storage is now tied to the Google OAuth Client ID
in Windows Credential Manager; older unbound tokens migrate after a successful
refresh. A changed client ID or a genuine invalid_grant requires reconnecting.
Transient Google token endpoint failures (including HTTP 503) do not cause local
credentials to be deleted or labeled as expired.

Pennyglide separately displays a 30-day import inactivity warning when the
most recent confirmed Gmail transaction date is more than 30 days ago.
It is not a logout, cannot control Google token validity and does not mean
there were no actual bank transactions.

## 2. Confirm the actual Mandiri sender address

Inspect the genuine Gmail notification From address and, preferably, Show original for
SPF/DKIM/DMARC. Do not guess the bank domain or trust display name alone.
Run:

    cd E:\Pennyslide\backend-rust
    Copy-Item .env.example .env

In the local .env set:

    PENNYGLIDE_DATA_MODE=personal
    PENNYGLIDE_DB_PATH=data/pennyglide-personal.sqlite3
    PENNYGLIDE_GMAIL_SENDERS=verified-real-address@example.com

Replace the placeholder with the actual verified sender. Multiple From addresses are
comma-separated. The app will refuse sync if no sender is configured.

The PERSONAL database is separate from the old demo database. It starts with an empty
transaction history, zero goal allocations and zero recorded balance. Add your real bank
balance through Pennyglide's manual reconciliation form. Do not point personal mode at
the demo database: its seeded values would then remain mixed with real records.

## 3. Run and authorize

Terminal A (backend):

    cd E:\Pennyslide\backend-rust
    cargo run

Terminal B (frontend):

    cd E:\Pennyslide\frontend
    npm run dev

Open http://127.0.0.1:9999 then select the EMAIL IMPORT card. Choose Connect Gmail
with Google OAuth; complete consent at Google's website.

After redirect, choose Scan Gmail now. When the backend starts again after
the laptop was off, it also performs an automatic read-only Gmail catch-up if
OAuth credentials and the verified sender allowlist are present, then polls
every 3 minutes. No Gmail network requests occur without consent.
The automatic scan window is based on the last fully completed checkpoint,
with a small overlap and a 365-day cap; first run checks the last 90 days.
Each scan is limited to 500 matching messages. Truncated scans NEVER
advance the completed checkpoint. See [GMAIL_OFFLINE_CATCHUP.md](GMAIL_OFFLINE_CATCHUP.md)
for coverage warnings, limits and the required manual approval of candidates.

After any scan, Data sources shows a privacy-safe breakdown of why emails were skipped:
sender mismatch, unavailable text/HTML body, unrecognized success status,
unsupported transaction type, missing/invalid recipient or missing/ambiguous amount.
Only counts and predefined reason labels are returned; raw email content is never
included in diagnostics. If all messages are skipped, inspect those counts before
adjusting parser rules. Do not guess that a skipped message is a non-transaction.

The parser also recognizes HTML templates where labels and values are adjacent
inline elements (for example Penerima TOKO and Nominal Transaksi Rp 3.000,00).
Unrecognized payment and transfer notification formats have separate safe diagnostic
codes, but are NOT auto-imported. The user must still confirm parsed candidates.

If older bank emails show as duplicates but there are no candidates, choose
**Reprocess last 7 days** or **Reprocess last 30 days** in Data sources. These
explicit actions read up to 500 matching messages in the selected rolling window,
including messages an older parser marked seen.
It never resets, deletes or re-adds approved/rejected candidates; email IDs remain
deduplicated. The summary reports scanned, reprocessed, added, skipped and duplicates.
Do not assume a successful scan proves all bank transactions are represented.

## Unified review queue and category learning

The **Transactions > Needs review** panel includes two distinct states:
- Pending Gmail candidates are unverified and **not yet in the ledger**.
  Confirm & add records exactly one transaction; Ignore rejects the candidate.
- Recorded transactions marked for category review are already part of the ledger.
  Changing their category does not record another transaction.

The Overview review count includes both. A candidate may be visible in Data sources
and Transactions simultaneously; these are two views of **the same candidate**,
not duplicates.

Suggestions are never automatic confirmation. An explicitly remembered merchant
rule can suggest its category. Otherwise two or more previous confirmed transactions
with the **same merchant, payment method and direction**, consistently categorized,
may provide a suggestion. A conflicting history produces no suggestion. The user
may override or leave a merchant-specific rule unsaved. Generic bank/payment channel
names, including bare QRIS/Livin channel labels, are not learned as merchant identities.

After each Gmail scan, the summary reports newly extracted income and expense
candidates separately. Zero incoming candidates does NOT prove no money was received.
Some incoming notices may have a different verified From sender or an unsupported
format. To investigate missing deposits, inspect a redacted sample of the bank
notification and verify its authenticated From address. Do not allowlist arbitrary
unknown senders or infer transaction direction from the merchant name alone.

## 4. Review and confirm

Review recipient, amount, date, transaction kind, method and category in the EMAIL IMPORT
drawer. Confirm & add stores a local transaction, or Ignore rejects the candidate.
Neither action alters the actual bank account. Approving a candidate creates a
local ledger transaction and affects Pennyglide's estimated available balance when
the recorded baseline applies. No full Gmail body is kept locally.

The Gmail parser is conservative. It first checks exact sender address allowlisting,
then supports MIME text/plain and text/html bank notifications. Currently supported
candidate formats include QRIS Pembayaran Berhasil with separate Penerima,
Nominal Transaksi and Tanggal fields; successful outgoing transfers with recipient
and nominal; and incoming credits with an explicit received/success status,
named Pengirim and amount (for example Jumlah Diterima). Income classification
is conservative; unknown incoming formats are skipped rather than guessed. Rp 3.000,00 means Rp 3,000 (not 300,000).
Merchant names containing parkir get an unverified Parking suggestion; all
candidates still require your approval.

Other notification formats are skipped and counted; Gmail message IDs may be marked
seen even when a format was unsupported. Reprocess last 7/30 days intentionally
retries such historical messages without reimporting previously reviewed candidates.
The app never stores full email HTML, account/PAN/reference fields or OAuth tokens
in the SQLite transaction ledger. Real-world coverage is not yet verified.

## 5. Disconnect / troubleshooting

Disconnect Gmail removes the locally saved refresh token from Windows Credential
Manager. It does not delete manually accepted transactions. For complete revocation,
use https://myaccount.google.com/connections .

- Gmail not linked: confirm Web Application OAuth JSON and own-account Test user.
- redirect_uri_mismatch: register exactly http://127.0.0.1:9998 under the Web client
  Authorized redirect URIs (no slash). Verify the client ID matches the downloaded
  JSON, and restart the Rust API after replacing it.
- Sender filter missing: set real sender addresses in .env, restart Rust.
- Token expired: reconnect, especially when OAuth is in Testing mode.
- No candidates: use Reprocess last 30 days to retry old notifications, and review
  reason counters. Incoming credits without an explicit sender may remain skipped.
  Check skipped and reprocessed counts, sender filter, MIME format and whether the
  notification includes unambiguous nominal and recipient fields.
- Local frontend port is 9999; Rust API and OAuth callback port are 9998.

Local API endpoints: GET /api/gmail/status; POST /api/gmail/connect;
GET /api/gmail/callback; POST /api/gmail/sync; GET /api/gmail/candidates;
POST /api/gmail/candidates/{id}/approve; POST /api/gmail/candidates/{id}/reject;
POST /api/gmail/disconnect.


## Manual income (without Gmail)

From Overview or Transactions, select Add income in the personal workspace.
Enter the actual received date, descriptive payer/source, whole-rupiah amount and
an optional note. The backend validates the input and writes a confirmed
income transaction with method=Manual and category=Income to the personal
SQLite ledger only. It updates Available to Spend, Reports and Cash Flow
without any bank API or Gmail access. A random source identifier distinguishes
manual entries.
Do not record transfers between your own accounts as income; doing so falsely
increases cash flow. If the opening/current balance already includes an incoming
payment, reconcile carefully to prevent counting it twice.

## Balance baseline and estimated available funds

Pennyglide never reads your live bank account. For a personal workspace, the recorded
baseline is treated as an **opening balance** unless you explicitly create a current
snapshot. Existing personal balances from earlier versions are interpreted as
openings because users may have entered starting balances before importing records.
The opening balance is assumed to precede **all transactions currently in this
local ledger**, not necessarily just 30 days of Gmail history. Confirm that this
matches the real date on which you established your opening balance.

    Estimated balance = opening balance + recorded income - recorded expenses
    Available to spend = max(0, estimated balance - virtual goal allocations)

Gmail candidates do not change this calculation until explicitly confirmed. If
income is missing or emails were skipped, the projected amount can be inaccurate.

In the balance dialog, select **Current bank balance (reconcile)** when entering
an actual balance already reflecting prior transactions. The app takes a new
checkpoint and excludes older dated transactions, avoiding double-counting historical
backfills. Since imported email records currently store a date but not a verified
transaction time, same-day backfills may require another manual reconciliation.

Select **Opening balance** only when the amount is before the recorded transactions
you intend to include. Do not enter today's real bank balance as an opening balance
unless your ledger is empty. Historical data and database files are never deleted
during this change.
