# Pennyglide — Private Alpha security and recovery audit

Status: first hardening pass only. NOT ready for public hosting, SaaS, or
general public desktop distribution.

## Scope and tested findings

1. Local Rust backend listens on 127.0.0.1; CORS allowed the Vite frontend.
   CORS alone did not validate Host or protect against all cross-site
   browser-origin and DNS-rebinding scenarios.
2. Added a Host/Origin/Sec-Fetch-Site guard to the local API.
   Only localhost/127.0.0.1 on the configured API port and the fixed Vite
   frontend port 9999 are accepted. Browser cross-site calls are rejected.
   Google OAuth's GET-only callback navigation is narrowly exempted
   from the cross-site navigation check; its state validation is unchanged.
   Responses include no-store, nosniff and no-referrer headers.
3. A per-process random local API token is now required for sensitive
   endpoints. The Vite Node proxy reads the token from an ignored local file,
   never from React browser code. This reduces direct unauthenticated local
   access, but is **NOT** strong user authentication: another local process
   running with the same Windows account could read the token file or forge
   browser headers. Do not expose Rust as a public internet service.
   See [LOCAL_SECURITY_AND_MIGRATIONS.md](LOCAL_SECURITY_AND_MIGRATIONS.md).
4. Downloadable consistent SQLite snapshots are available in Reports for
   the personal workspace. SQLite online Backup API captures committed
   WAL changes and converts the output to one portable SQLite file.
   Backup integrity, foreign keys, workspace mode and core tables are
   checked. The temporary file and its WAL/SHM sidecars are cleaned up.
   File export is capped at 200 MB; backup locking timeout is bounded.
5. Recovery is deliberately **non-destructive**. The CLI validates the
   backup and restores it into a NEW file path only. It refuses to
   overwrite existing SQLite files and does not touch the running personal
   database. The restored database can be selected later by setting
   PENNYGLIDE_DB_PATH after stopping Rust.
6. No Google OAuth credentials are included in backups from Windows
   Credential Manager. Users may have to reconnect Gmail after migration
   to a new machine. SQLite backups DO contain unencrypted financial
   transactions, import records and investment allocations.
7. A high-confidence scan of the CURRENT remote GitHub branch tree
   inspected 36 text/config files and found no matching embedded GitHub
   tokens, Google API keys, OpenAI-style keys, private PEM keys or obvious
   long hardcoded secret assignments. **NOT** a full Git-history scan,
   binary-asset audit or guarantee against all secret exposures.
8. Rust tests, React production build, and isolated HTTP tests passed
   for hostile Host/Origin/Cross-Site requests, normal Vite Host behavior,
   Gmail OAuth callback guard, backup download, integrity verification
   and restore to a new file. Real Windows/macOS runtime testing and
   an actual Gmail OAuth consent redirect have not yet been performed.

## User data backup

In the **personal** workspace, open **Reports** and click
**Backup all local data (.sqlite3)**. The browser saves a plaintext SQLite
file with local financial information. Do NOT upload it to public sites
or commit it to GitHub. Store it in an encrypted/private location.

You can verify the downloaded file offline using the Rust backend:

    cd E:\Pennyslide\backend-rust
    cargo run -- --verify-backup "C:\path\to\Pennyglide_Private_Backup_YYYYMMDD_HHMMSS.sqlite3"

Non-destructive recovery:

    cargo run -- --restore-backup-to-new "C:\path\to\backup.sqlite3" "data\pennyglide-recovered.sqlite3"

The second command REFUSES to overwrite any existing destination.
After verifying the restored copy and **stopping the app**, you may
configure PENNYGLIDE_DB_PATH to point at the recovered file, then
restart the Rust backend. Keep the original database until migration
checks and all balances pass. Never use a backup file in a public
frontend deployment. Note that this restore workflow has not been
tested on the user's Windows laptop.

## Release blockers and priority

### Critical — before a public download or open source release

- [ ] Review entire Git history and binary assets for secrets (not just HEAD).
- [x] Add development-mode server-only local API handshake; tested through
      actual Vite proxy and Rust request/response path.
- [ ] Audit same-user local processes, token file ACLs, authenticated Tauri
      IPC, downloads and privilege separation for public desktop users.
- [ ] Obtain a clean Windows installation and restore test on a separate
      account/device; verify browser-origin and Gmail OAuth behavior.
- [x] Establish atomic SQLite v1->v2 migration with durable Gmail
      backfill queue, automatic private pre-upgrade snapshots, future
      version rejection and rollback-on-failure tests.
- [ ] Add explicit forward migrations for all future schema releases and
      a tested Windows rollback/recovery drill.
- [x] Clean Linux pnpm 12.21.0 offline install and TypeScript/Vite build
      pass with exact lockfile and explicit esbuild-only allowBuilds.
- [ ] Repeat clean install, credential handling and build tests on Windows.
- [ ] Review third-party dependency advisories/licenses and establish
      a repeatable vulnerability-scanning process.
- [ ] Complete Google's public OAuth verification and check restricted
      Gmail scope/data-handling requirements before supporting public users.
- [ ] Add data retention, backup encryption strategy, security contact,
      signed release/update mechanisms and user-facing privacy policy.

### High — before broader investment use

- [ ] Reconcile pooled virtual balances and holdings to official broker
      confirmations and ensure legally meaningful participant rights.
- [ ] Finish corporate-action handling, edit/reversal edge cases,
      source-of-truth reconciliation and missing/stale price policies.
- [ ] Verify actual IDX EOD vendor schema, rights for display/derived
      P&L/export and quote correctness. Provider adapter remains disabled.
- [ ] Verify finance exports, personal cash transfers and backup recovery
      with realistic but sanitized test fixtures.

## Dependency reproducibility

The Rust application now includes a Cargo.lock generated by the tested
build, and the Vite frontend includes its pnpm-lock.yaml. Locked Cargo
tests pass and the existing Node dependency installation builds React.
The previous policy used deprecated onlyBuiltDependencies, ignored by
pnpm 12. It is replaced with an explicit allowBuilds decision for
esbuild alone. A **clean Linux offline frozen-lockfile install and
production build succeeded** after this narrow change, without
globally allowing unreviewed dependency scripts. Windows installation
and release packaging are still untested.

## Next private-alpha increment

The read-only Gmail poller now catches up automatically after laptop restart,
using the last **fully completed** checkpoint with overlap, a first-upgrade
90-day conservative scan and 365-day cap. Long backfills are partitioned into
durable seven-day-or-shorter windows that automatically split after
a 500-message page budget. Incomplete/blocked windows never advance
the checkpoint. Messages become pending candidates for approval, never
silent changes to bank balance or transactions. See
[GMAIL_OFFLINE_CATCHUP.md](GMAIL_OFFLINE_CATCHUP.md).

No public visibility switch, production upload, Gmail credential sharing,
user-database modification or cloud service has been executed in this
hardening pass. Local migration code was tested only against synthetic DBs.

## Optional Investments module

The Investments module now defaults to disabled on personal and demo
workspaces. Users in a personal workspace opt in through Workspace modules;
disabling it hides desktop/mobile navigation and reports, blocks direct
Investment HTTP routes and pauses optional EOD polling without deleting any
portfolio data. The setting is stored in the SQLite settings table.
The opt-in is **a feature control**, not a separate permissions boundary
for different users sharing the same operating-system profile.
Tests cover opt-in persistence across server restart and preserving
previously entered synthetic investor records after opt-out.

## Latest incremental backfill/security audit follow-up

- [x] Version 2 SQLite migration now provides durable Gmail recovery
      windows that split 500-message Gmail listing overflows, survive
      local restarts and do not advance the full checkpoint early.
- [x] Synthetic 1,200-email timestamp coverage, incomplete-window
      restart and one-second blocked flood tests were added.
- [x] Current Git history across three branches (26 reachable commits,
      197 unique blobs) scanned for high-confidence credentials. Only
      obvious OAuth template placeholders were flagged.
- [x] Current pnpm dependency audit returned no advisories.
- [ ] GitHub Dependabot Alerts are disabled; configure them after
      reviewing account security settings.
- [x] Run official RustSec cargo-audit 0.23.0 against backend Cargo.lock
      and a current 2026-11-17 advisory database.
- [ ] Fix or explicitly mitigate **7 RustSec advisories** affecting
      libsqlite3-sys 0.30.1 and zip 4.6.1; 2 unmaintained
      warnings were also found. See
      [RustSec/OAuth/Windows validation](RUSTSEC_OAUTH_WINDOWS_VALIDATION_2026-11-17.md).
- [x] Add synthetic Gmail OAuth PKCE, state, expiry, replay and exact
      readonly-scope tests (82/82 Rust unit tests passed).
- [ ] Validate actual OAuth via user-authorized Windows and run patched
      HTTP end-to-end tests; no real Gmail access was attempted.
- [ ] Run manual-only Windows CI and actual authorized local
      Windows/OAuth/backup tests; Windows gateway returned HTTP 429.
- [ ] Approve separate Tauri IPC proof of concept before packaging.

Evidence and remaining caveats are recorded in
[Security Review](SECURITY_REVIEW_PRIVATE_ALPHA_2026-11.md),
[Windows Runbook](WINDOWS_VALIDATION_RUNBOOK.md), and
[Tauri Release Readiness](TAURI_RELEASE_READINESS.md).
