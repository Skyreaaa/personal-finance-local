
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
External + Testing refresh tokens generally expire after seven days; reconnect if needed.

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

After redirect, choose Scan Gmail now. The backend polls every 3 minutes after you
have authorized Gmail and configured real sender addresses; there is no first-run
background scan before consent. It scans up to 500 recent matching messages per run
and returns a truncated warning if the limit is reached. Scans cover the last 90 days.

## 4. Review and confirm

Review recipient, amount, date, transaction kind, method and category in the EMAIL IMPORT
drawer. Confirm & add stores a local transaction, or Ignore rejects the candidate.
Neither action changes the user's bank balance. No full Gmail body is kept locally.

The current parser is deliberately conservative: it expects a bank name, successful
transaction wording, a rupiah amount and explicit Penerima: or Merchant: field in
text/plain. Other email formats are skipped and counted, not falsely reported as
fully imported. Validate against redacted examples from your own bank emails later.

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
- No candidates: review sender allowlist, skipped count, message format and plaintext.
- Local frontend port is 9999; Rust API and OAuth callback port are 9998.

Local API endpoints: GET /api/gmail/status; POST /api/gmail/connect;
GET /api/gmail/callback; POST /api/gmail/sync; GET /api/gmail/candidates;
POST /api/gmail/candidates/{id}/approve; POST /api/gmail/candidates/{id}/reject;
POST /api/gmail/disconnect.
