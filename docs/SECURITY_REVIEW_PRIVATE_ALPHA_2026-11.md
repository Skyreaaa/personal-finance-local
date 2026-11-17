# Pennyglide private-alpha security review — 2026-11-17

Release verdict: NOT READY for public SaaS or unreviewed desktop downloads.

## Private Git history / credential scan

- All three currently returned branches were reviewed:
  main, feat/pennyglide-gmail-oauth and feat/pennyglide-figma-v2-calm.
- These branches contain 26 unique reachable commits; no tags were
  returned. All 26 recursive trees were fetched without truncation.
- 197 unique historical Git blobs were read and scanned; none failed
  or exceeded the 250-KB scan limit.
- High-confidence patterns covered common GitHub, OpenAI, Google,
  AWS and Slack token formats, PEM private keys and long OAuth fields.
- Only two client_secret pattern hits occurred. Both were verified
  obvious placeholder values in versions of the sample Google OAuth
  configuration; no production credential was identified.
- No tracked SQLite or real .env file appeared in scanned trees.
- This is NOT a guarantee: orphaned/force-pushed/unreachable commits,
  proprietary unknown secret formats, external backups and binary
  exfiltration are outside the performed scan.

## Dependency and infrastructure status

- Frontend: pnpm audit --audit-level high reported zero vulnerabilities
  across its then-current reported dependency graph (138 packages in the final pnpm audit output).
- The previous pnpm 12 clean-install blocker was fixed by using the
  official allowBuilds map for esbuild only; a fresh Linux
  frozen-lockfile offline installation and production build PASSED.
  Windows fresh installation remains untested.
- GitHub Dependabot Alerts returned HTTP 403 because alerts are
  DISABLED for the repository. No security setting was changed.
- RustSec/cargo-audit was not installed in the sandbox; Rust advisory
  status is UNKNOWN, not clean.
- A manual-only GitHub Actions workflow now defines Rust tests,
  pnpm audit, RustSec cargo audit and Windows build smoke. These
  hosted workflow jobs have NOT yet run. Triggering them later may
  use GitHub private-repository Actions minutes.

## Local security limits

- Rust listens on loopback, checks Host/Origin and requires a
  per-start token for sensitive finance/Gmail endpoints.
- The Vite Node development proxy injects the token server-side.
  The production browser JavaScript build was checked and did not
  contain that local token header or filename.
- An attacker process using the same OS account can potentially
  read the local token and SQLite files. This is NOT production
  multi-user authentication. Windows NTFS ACLs remain untested.
- SQLite backup downloads are PLAINTEXT and contain personal finance
  records. Windows Credential Manager OAuth secrets are separate.
- Do not publish the local Axum API or expose it through a public tunnel.

## Windows and OAuth limitations

The read-only Windows desktop gateway probe returned HTTP 429.
No clean Windows install, actual Gmail consent, authorized mailbox
recovery, Windows backup restore or signed binary test was run.

## Public release decision

Keep GitHub private. Before release, perform RustSec scan,
Windows ACL review, verified OAuth handling and privacy requirements,
licensed market-data rights review, documented software licenses,
a vulnerability disclosure procedure and a signed installer.


## 2026-11-17 RustSec and Gmail OAuth follow-up

The official RustSec cargo-audit 0.23.0 run FOUND 7 advisories:
one in libsqlite3-sys and six in zip, plus 2 unmaintained
warnings (chrono/fxhash). The Rust dependency status is now
**known vulnerable** and remains a public-release blocker,
not an unchecked status. See
[RustSec/OAuth/Windows validation](RUSTSEC_OAUTH_WINDOWS_VALIDATION_2026-11-17.md).

The OAuth unit regression suite reached 82/82 PASS after an
invalid-state callback denial-of-login fix. Production HTTP
OAuth and Windows testing remain pending due to sandbox/agent
access constraints.
