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
