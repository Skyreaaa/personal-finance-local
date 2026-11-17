# Pennyglide — RustSec, OAuth and Windows validation checkpoint

Date: 2026-11-17
Branch: feat/pennyglide-gmail-oauth
Verdict: NOT READY FOR PUBLIC RELEASE.

## 1. RustSec audit: verified findings

Official cargo-audit 0.23.0 binary from the rustsec/rustsec
GitHub release was run against backend-rust/Cargo.lock.
The RustSec advisory database contained 1,527 advisories;
its last reported update was 2026-11-17.

Found 7 vulnerability advisories affecting 2 locked dependencies:

- libsqlite3-sys 0.30.1 (via rusqlite 0.32.1):
  RUSTSEC-2026-0459 / CVE-2026-119375.
  RustSec reports patched versions >=0.39.0.
- zip 4.6.1 (via rust_xlsxwriter 0.90.2):
  RUSTSEC-2026-0369, RUSTSEC-2026-0367,
  RUSTSEC-2026-0545, RUSTSEC-2026-0368,
  RUSTSEC-2026-0429 and RUSTSEC-2026-0548.
  RustSec reports fixes in zip >=9.0.5 for the full group.

Two unmaintained warnings were reported:

- chrono 0.4.45: RUSTSEC-2026-0543.
- fxhash 0.2.1 (via selectors and scraper):
  RUSTSEC-2025-0057.

Many zip advisories target *archive extraction*, while
Pennyglide's current rust_xlsxwriter integration writes XLSX
ZIP archives. This reduces some currently demonstrated exploit
paths, but is not an exemption or a proof of safety.
The SQLite advisory can matter where untrusted SQLite databases
are opened. Keep restore files and external inputs untrusted.

No dependency was upgraded automatically: both are widely used
across financial calculations, migrations and XLSX export. Current
published direct crates include rusqlite 0.43.0 and
rust_xlsxwriter 0.102.0, but actual resolved patched transitive
versions and API compatibility remain to be verified using a
separate test branch with full report regression tests.

**Release gate remains RED** until the dependency audit is clean
or each finding has a documented, appropriately controlled and
approved mitigation with independent review. Never suppress the
advisory warnings simply to make CI green.

## 2. Gmail OAuth security testing

Four additional synthetic unit tests were written for:

- Google authorization URL: HTTPS Google host, PKCE S256,
  random 43-character verifier/state, exact gmail.readonly
  scope, stable loopback redirect and no verifier in the URL.
- Wrong OAuth callback state does not cancel valid pending
  consent. A matching state consumes its verifier exactly once;
  callback replay fails.
- Expired pending state is rejected after 600 seconds.
- Token scope must include the exact Gmail read-only scope,
  not only gmail.modify or an unrelated prefix.

A defect was fixed: previously a GET callback with a wrong
state consumed the pending login attempt before checking the
state, permitting nuisance cancellation of legitimate consent.
This patch preserves legitimate state after an invalid callback
while still rejecting the attack.

The entire Rust unit suite reported **82/82 PASS** in the
isolated Linux test sandbox after this patch. A separate attempt
to rebuild the HTTP binary triggered sandbox resource/health
failure, so **patched HTTP end-to-end and actual OAuth consent
have not passed**.

No Google login was initiated; no email body, access token,
refresh token, actual bank credentials or personal database was
accessed. Live OAuth requires explicit end-user consent and a
reachable authorized Windows runtime/keyring. The Gmail scope
is restricted and public-app Google verification may be required.

## 3. Windows validation

The authorized Windows desktop agent returned HTTP 429 when
queried for its connection. Therefore clean install, NTFS ACL
checks, Gmail consent, keyring persistence, data recovery and
interactive Windows UX tests are **NOT DONE**.

The GitHub API listed zero available workflows because the
manual-only workflow is currently in a non-default feature
branch (or otherwise not registered). No Windows Actions job
was executed; main remained untouched. Running a workflow
may use private-repository Actions minutes.

## 4. Required next actions

1. Prioritize a branch-isolated update of rusqlite and
   rust_xlsxwriter to versions that resolve the 7 RustSec
   advisories. Require all Rust tests, SQLite migration and
   actual XLSX archive regression tests before merging.
2. Complete patched HTTP OAuth regression tests against
   local synthetic OAuth client settings; never exchange
   real codes without the user's own consent.
3. Reconnect an authorized Windows agent, then follow
   WINDOWS_VALIDATION_RUNBOOK.md on an isolated test account
   and a sanitized database.
4. Make the manual-only workflow discoverable through a
   separately approved CI configuration decision; do not
   silently merge financial code to main.
5. Only after these security gates can a separate Tauri IPC
   proof of concept be considered for public distribution.
