# Pennyglide — Tauri desktop release readiness

Status: architecture audit only. No Tauri app or Windows installer
was created; no repository visibility or brand identity changed.

## Technical decision

The current React/Vite interface communicates with a loopback
Rust/Axum backend. In development, a Node Vite proxy injects a
per-start authorization token. That proxy DOES NOT exist in a
compiled desktop webview. Packaging the current frontend as-is
will break finance API requests.

Option A: keep an embedded localhost Axum backend and create a
native-to-localhost bridge. Less initial refactoring, but retains
loopback exposure, port lifecycle and same-user token risks.

Option B: use Tauri commands/IPC with narrowly scoped capabilities
and reuse existing Rust business logic beneath this boundary.
Requires more deliberate migration but better desktop isolation.
Recommended for a public privacy-first desktop finance product.
A proof of concept should first use a synthetic SQLite database
and read-only IPC calls in a separate branch.

## Release gates

- [ ] Approve the Tauri API/IPC approach before a major migration.
- [ ] Choose Windows app identity, user-specific data directory,
      instance locking and secure file ACLs.
- [x] SQLite schema v2 with atomic migration, backup and
      synthetic upgrade tests implemented.
- [ ] Verify v1/v2 upgrades, backup restore and financial calculations
      on a clean Windows user account.
- [ ] Verify Gmail PKCE callback, restricted scope verification,
      read-only sync and reconnect with explicit user consent.
- [ ] Verify EOD provider contract and real API response before
      automated live-money portfolio valuation.
- [ ] Handle broker legal/beneficial ownership, stock splits and
      suspended assets for actual investment tracking.
- [ ] Add signing and secure update mechanism (MSI/NSIS/other)
      and test install, upgrade, uninstall and data preservation.
- [ ] Verify default-off Investments, responsive layout, keyboard
      navigation, focus, errors, offline boot and sleep/resume.
- [ ] Run/manual approve GitHub CI security and Windows smoke jobs.
- [ ] Complete licenses, security disclosure and privacy policy
      before making any part of the repository public.

## Recommended sequence

First finish local backfill reliability and run Windows tests.
Then build an isolated Tauri read-only IPC proof of concept.
Only after its threat model, data location, OAuth plan and
upgrade safety are approved should the existing finance routes
be migrated gradually. Avoid a second cloud backend: it adds
infrastructure cost without serving the local-first requirement.
