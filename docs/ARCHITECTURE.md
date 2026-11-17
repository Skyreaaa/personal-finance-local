# Pennyglide architecture and next steps

## Current

Browser / React (Vite on localhost:9999) → Rust Axum API (127.0.0.1:9998) → SQLite `backend-rust/data/pennyglide.sqlite3`. Python FastAPI fallback also uses port 9998 with a separate SQLite database; start only one backend at a time.

Financial primitives:

- Transaction: **income/expense**, amount, method (QRIS/Transfer/Debit), spending category, sender/recipient, needs-review flag, source ID.
- Goal: target and **virtual allocated** amount. `bank_balance` is the latest user-verified balance; `available = max(0, bank_balance − sum(goal_allocations))`. When allocations exceed balance, the difference is reported as uncovered/unfunded.
- Category rule: merchant → category, created from explicit user correction. Ambiguous people/recipients must remain reviewable.
- Simulator: months to reach target based on `(recorded income − recorded expenses)` with conservative/realistic/optimistic multipliers. Do not use as financial advice.
- Streak: count logged allocation weeks; demo starting goals do not create false streak history.

## Planned secure Gmail read-only sync (not currently implemented)

1. Obtain **redacted** real Mandiri email samples (QRIS, transfer, credit, debit, and failure) to validate the parser. **Do not send raw bank identity or credentials.**
2. Determine which transaction types actually produce email and verify official sender domains; never filter by a guessed domain.
3. Create personal desktop OAuth client in Google Cloud. Only request the least necessary Gmail read scope. Never commit OAuth credentials/tokens.
4. Store refresh tokens on the local machine with OS-protected storage when feasible. Provide disconnect/revoke controls.
5. Add a Gmail service adapter that gets candidate messages, parses amount/date/method, verifies status, and attaches source ID. Default unknowns to review. Deduplicate by source ID.
6. Add optional local three-minute polling only while the backend runs, plus a manual Sync Now action. Track last-sync/error state; no fake success.
7. Compare several days of Gmail-derived transactions with bank statement and user-verified balance. Add correction flow for missing/duplicate entries.
8. Security review before connecting private email. OAuth read-only access is still sensitive because Gmail message contents may be readable.

## Future improvements

- Canonical transaction date parser and robust localization for Mandiri actual email templates.
- Custom category tree and recurring payment detection with confirmation.
- Persisted user-configurable weekly streak threshold and grace-week rules.
- Robust budget/savings score methodology and evidence-based definitions.
- Multiple accounts and bank-balance reconciliation audit trail.
- State-driven loading/empty/error UI and end-to-end browser accessibility tests.

**Figma is design source, not a guaranteed pixel-perfect production specification.** The CSS intentionally borrows the type hierarchy, materials, and palette without shipping external image assets.
