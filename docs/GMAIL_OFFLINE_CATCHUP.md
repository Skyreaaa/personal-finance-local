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
   It checks immediately on startup and then every 3 minutes while
   the process stays open.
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
- Each scan is bounded to **5 pages x 100 matching emails = 500 IDs**.
  If more matching messages remain, the report is marked truncated,
  the successful checkpoint is not advanced, and the UI warns that
  the history is incomplete. Large-volume historical backfills need
  later incremental windowing before claiming complete coverage.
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

## Future improvement before public release

Implement date-partitioned incremental backfill for mailboxes with
over 500 bank notifications in the chosen window. Currently the app
retries and makes the limitation explicit rather than silently
marking an incomplete history as synchronized.

This feature is tested with synthetic timestamps and SQLite fixtures;
**no real user's Gmail mailbox has been scanned in the isolated tests**.
