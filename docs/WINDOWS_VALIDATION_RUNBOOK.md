# Pennyglide — Windows test runbook (pending)

Current state: NOT EXECUTED on the user's laptop. The Windows
desktop agent was unavailable (HTTP 429). Run on an authorized
clean Windows 11 test account or VM, not real personal data.

1. Pull private branch feat/pennyglide-gmail-oauth only after safely
   saving local uncommitted work. Use an isolated SQLite fixture.
2. Install Rust, Node 24 and Corepack. Run in backend-rust:
       cargo test --locked
   Then in frontend:
       corepack pnpm install --frozen-lockfile
       corepack pnpm run build
3. Start Rust and Vite locally. Check Host/Origin guards and the
   per-process API token: direct unauthorized finance request -> 401,
   allowed local proxy request -> 200, token rotates on Rust restart.
4. Confirm Investments is OFF at first run, can be enabled in personal
   Workspace modules and preserves broker/participant/lot data on OFF.
5. Download SQLite backup, verify integrity, restore to a NEW filename,
   compare synthetic finance/investor records and confirm overwrite
   to existing file is refused.
6. Prepare a copy of a schema v1 fixture, upgrade to v2 and confirm
   a verified pre-upgrade snapshot and preserved transactions.
7. With specific authorization only, check actual Gmail OAuth and
   read-only restart catch-up. Reconcile against statements and verify
   that pending candidates never post automatically. Test more than
   500 synthetic notifications and interrupted incremental backfill.
8. Check UI responsiveness, accessibility, keyboard focus, empty/error
   states, offline restart, Windows Defender, and sleep/resume.
9. Record every pass/fail and keep OAuth tokens, bank email bodies
   and personal financial data out of logs and screenshots.

Repeat all applicable tests after creating a real signed installer;
a successful source build is not proof of a working desktop release.


## OAuth-specific acceptance after the 2026-11-17 patch

- [ ] With **synthetic** OAuth config, verify POST /api/gmail/connect
      creates a PKCE URL with read-only Gmail scope and unpredictable
      state, without exposing a code verifier or client secret.
- [ ] A wrong-state callback returns HTTP 400 without cancelling
      the legitimate pending flow; replay or expired state is rejected.
- [ ] With the user's explicit Google consent, verify the exact
      allowed localhost redirect URI and Windows Credential Manager
      persistence. Do not capture codes or tokens in logs.
- [ ] A revoked refresh token yields reconnect-required while
      preserving prior approved financial transactions.
- [ ] Reconcile recognized email notifications against bank records;
      missing email is not evidence of no bank expenditure.

Actual Windows testing remains pending because the connection
endpoint returned HTTP 429 in this session.

## Owner decision — deferred personal-device validation (2026-11-17)

The project owner has explicitly deferred hands-on Windows validation and
real Gmail OAuth/Google consent tests until they can run them personally.
This is a scheduling decision, NOT a passing test result.

- [ ] Owner: run the clean Windows install/build, backup/restore, database
      migration, protected local API and Investments OFF/ON checks.
- [ ] Owner: authorize/test Google Gmail OAuth consent, reconnect and
      the read-only import on their own account when ready.
- [ ] Record observed results as PASS/FAIL with secrets and real financial
      records redacted. Do not request credentials in chat.
- [ ] GitHub Windows Actions workflow is still not registered/dispatched.
      Do not move CI to main merely to bypass this decision.
- [ ] Do not publish, deploy, or claim Windows/Gmail live acceptance while
      these tasks are pending.

Development may proceed on an isolated Tauri IPC experiment, with
synthetic data and without altering the active Pennyglide application.
