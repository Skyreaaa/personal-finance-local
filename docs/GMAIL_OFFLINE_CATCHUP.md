# Pennyglide Gmail: offline spending catch-up

Pennyglide is **local-first**. It does not need a running server 24 hours
a day. When the Windows laptop is switched off, Pennyglide does nothing.
When Rust starts again, it attempts to scan eligible Gmail messages from
the offline period using the user's existing read-only Gmail authorization.

## Exact behavior

1. Start the Rust backend with a **personal** SQLite workspace.
2. After roughly 3 seconds, the Gmail poller checks whether a valid
   Google OAuth client configuration, saved credential and sender
   allowlist exist. It makes **no Gmail API requests** otherwise.
3. If configured, it computes a search lookback from the previous
   **fully completed** Gmail scan, including about two overlap days.
   The Rust backend creates a persistent SQLite recovery run with
   fixed UTC start/end timestamps. It checks on startup, then every
   three minutes while the process stays open. After restart, an
   incomplete run resumes from its saved pending windows.
4. The initial scan (or first scan after upgrading an older version
   with unreliable checkpoint semantics) conservatively rechecks the
   most recent **90 days**. Subsequent automatic catch-up lookbacks
   can expand up to **365 days** after a long offline period.
5. Only bank notification emails from configured/validated senders
   are fetched. Gmail IDs are deduplicated in gmail_seen. An approved
   candidate's source_id is unique, preventing duplicate ledger income
   or expenses on retry.
6. Recognized income/expense emails are stored as **pending candidates**.
   No money is automatically added or removed from the personal ledger.
   Review each item and approve it in the existing Gmail queue.
7. A Gmail API outage, expired/revoked consent or partial listing never
   advances the last-completed checkpoint. Failed attempts and
   truncated/incomplete status are exposed in Data sources.
8. If a successful scan would require messages older than 365 days,
   a persistent coverage warning is recorded. The app does NOT claim
   to have recovered the missing older period.

## Important boundaries

- A Gmail scan is NOT a bank statement. Cash purchases, bank transfers
  without notification email, unrecognized bank templates, deleted mail,
  other mail accounts and messages not matching the sender allowlist
  cannot be recovered automatically.
- Automatic backfill partitions the frozen recovery range into windows
  of up to seven days. Each window fetches at most **5 pages x 100
  matching emails = 500 IDs** in one attempt. If the listing contains
  more than 500, that window is split into two shorter UTC windows;
  the split children are queued persistently and retried on later ticks.
  Up to three windows are processed per scheduled pass to bound load.
- Search queries use fixed Unix-epoch after/before bounds rather than
  expiring Gmail page tokens. A window is marked completed only after
  every listing page in that bounded interval is examined. Replays after
  failure are safe because gmail_seen and transaction source IDs
  deduplicate previously seen records.
- **Only when ALL windows complete** does the saved last-completed
  checkpoint advance to the frozen recovery range end. Messages
  arriving after that timestamp are included in a future run.
- Exception: more than 500 matching messages in a roughly one-second
  interval cannot be split further by the chosen Gmail search time
  precision. Such intervals are marked blocked, prominently shown
  in status, and NEVER counted as completed. Reconcile against
  official bank statements; do not claim complete recovery.
- No email body is persisted. Gmail remains READ-ONLY; no mailbox
  changes are made by the import code.
- New pending records do not affect financial totals until explicitly
  approved, preserving review controls and preventing silent double
  counting.
- No OAuth refresh token is placed in source code, browser JavaScript
  or backups. The Windows keyring may require reconnection after
  an OS change or Google token invalidation.
- Offline history relies entirely on emails Google still makes
  available through the user's approved Gmail account.

## Recovery status

Existing Data sources panel now displays:

- Last fully completed scan (progress checkpoint)
- Last scan attempt
- Upcoming automatic scan window
- Pending review
- Warnings for pagination truncation, initial 90-day coverage and
  a historical gap older than the 365-day limit

Manual scans remain restricted to **7/30/90 days**, while parser
reprocessing remains restricted to 7/30 days. Manual partial windows
do not falsely advance the automatic full-coverage checkpoint.

## Release verification still required

Partitioned incremental backfill is implemented and unit-tested with
1,200 synthetic message timestamps, crash/resume SQLite window state,
and an unsplittable one-second flood. This does not validate actual
Gmail server query boundary semantics, API rate-limit behavior, bank
notification formats, or the user's Google OAuth consent flow.
These require authorized real-environment verification before release.

Manual Scan Gmail now remains a one-shot 7/30/90-day scan with a
500-ID page budget; the persisted incremental backfill is specifically
the automatic startup/scheduled workflow. Both paths retain the
manual transaction approval gate.

**No real user's Gmail mailbox was accessed in isolated tests.**
