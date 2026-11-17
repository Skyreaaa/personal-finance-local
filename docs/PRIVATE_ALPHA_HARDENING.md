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
3. **This is browser-origin mitigation, not user authentication.**
   A locally installed malicious process can forge HTTP headers and access
   the loopback-only API. The app MUST NOT expose its Rust API via a public
   tunnel or the internet. Public distribution needs an authenticated
   application boundary, stronger local-client origin isolation and
   permissions, and security review.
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
- [ ] Audit local authentication/trust boundary, unauthorized access from
      other local processes, downloads, and privilege separation for Tauri.
- [ ] Obtain a clean Windows installation and restore test on a separate
      account/device; verify browser-origin and Gmail OAuth behavior.
- [ ] Define a versioned SQLite migration strategy, upgrade/rollback and
      automatic pre-upgrade recovery backup before any schema rewrite.
- [ ] Test a clean frontend installation with lockfile and approved esbuild
      lifecycle script policy. Rust locked build passes; React production
      build passes with existing dependencies, but frozen offline pnpm
      install in this sandbox was blocked by esbuild script approval.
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
An offline fresh-install attempt with pnpm 12.21.0 matched the lockfile
but stopped on the build-script approval policy for esbuild 0.25.12;
this was NOT bypassed. Reproduce a clean Windows install and explicitly
review the necessary esbuild build script before closing this blocker.

No public visibility switch, production upload, key sharing, data
migration or cloud service has been executed in this hardening pass.
