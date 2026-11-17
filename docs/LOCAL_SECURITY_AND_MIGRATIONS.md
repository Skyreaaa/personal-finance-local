# Pennyglide local API handshake and SQLite schema versioning

Status: implemented for the existing **local Vite + Rust** development
workflow. Not a multi-user authentication system, not a secure
public-facing service and not yet validated on the user's Windows laptop.

## API access

- Rust binds to the loopback interface (127.0.0.1) on port 9998 by
  default. The existing Host/Origin/cross-site guard still applies.
- After binding its TCP port, each Rust process generates a **new random
  256-bit** URL-safe credential and writes it to an untracked, local file
  backend-rust/data/.local-api-token.
- The Vite development proxy reads the file **on every /api request** and
  replaces any client-supplied X-Pennyglide-Local-Token request header.
  The token never appears in built React JavaScript or a JSON API response.
- Sensitive direct API requests without the token return HTTP 401.
  Unsafe foreign Host/Origin requests remain HTTP 403, even with the
  correct token. GET /api/health and the GET-only Gmail OAuth callback
  remain exempt from the token check; the callback validates OAuth state.
- Vite dynamically reloads the token across Rust restarts; there is no
  need to restart Vite if the token rotates.
- If a custom token file is necessary, define PENNYGLIDE_LOCAL_AUTH_FILE
  as the same **absolute path** in the Rust and Vite process environments.
  If testing with a nondefault backend port, set PENNYGLIDE_API_PORT in
  both processes. Defaults work without any configuration changes.
- Token data must never be committed, pasted to chat, logged or written
  into frontend source files.

**Boundary:** the Vite proxy and local token mitigate direct accidental
access and browser-origin attacks; another process running with the
**same operating-system user permissions** may be able to read the local
file or impersonate the frontend. No production-grade multi-user
authentication, OS-level isolation or sandbox privilege separation
exists yet. Never expose the unauthenticated/local backend via a public
tunnel or directly deploy it as SaaS.

## SQLite schema version

- The first application-managed baseline was schema v1. The current
  version is **PRAGMA user_version = 2**, which adds persistent
  gmail_backfill_runs and gmail_backfill_windows tables.
- During startup, Pennyglide rejects unknown future schema versions
  **before** attempting to initialize any tables.
- Existing unversioned (version 0) Rust databases that already contain
  user workspace data are backed up into an ignored private
  data/backups/Pennyglide_PreUpgrade_v0_*.sqlite3 file, and the snapshot
  is verified before migration. The mechanism also backs up older Rust
  layouts without investment tables.
- Schema initialization and migration metadata run inside one SQLite
  IMMEDIATE transaction. Legacy seed blocks now use SAVEPOINTs, so
  failures can roll back the entire initialization/migration.
- Fresh databases do not generate redundant pre-upgrade backups.
  Existing version 1 databases are re-opened without reseeding data.
- A schema_migrations table records version and timestamp. Explicit
  v1-to-v2 migration records are now tested. Future schema changes must
  increment LATEST_VERSION and include tested forward migrations;
  this is not a claim of arbitrary future-version compatibility.
- Backup files contain raw financial records and are NOT encrypted.
  Store only in a protected local location. Google OAuth credentials
  in Windows Credential Manager are not included.

## Verified tests

- Rust unit tests: schema v0/v1 to v2, future-version rejection,
  no duplicate demo fixture seeding, backup integrity, old-schema
  snapshot preservation, and token-format checks.
- Isolated HTTP end-to-end: direct backend request without token
  receives 401; Vite proxy /api/dashboard succeeds; cross-origin
  request rejected with 403; protected backup download succeeds;
  restarting Rust rotates the token while Vite continues working.
- Real Gmail OAuth callback and full Windows runtime/installer tests
  remain outstanding.

## Release gates still outstanding

- Tauri-specific authenticated IPC and privilege separation design
  before shipping a desktop installer.
- Windows account/ACL review of private token and SQLite backup files.
- Full Git-history secret review, automated dependency advisory checks,
  clean-install repeatability, and controlled future schema upgrades.
- A real Google OAuth consent/reconnect test and read-only mailbox
  catch-up validation against the owner's own authorized environment.
