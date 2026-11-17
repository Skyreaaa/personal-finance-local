# Investments — Indonesian brokerage selector (foundation)

This is a local brokerage preference, not an integration with trading platforms.

## What is implemented
- New Investments tab in existing Pennyglide desktop and mobile navigation.
- A dropdown with twelve curated securities companies referenced in OJK / IDX public publications.
- Default: Ajaib (PT Ajaib Sekuritas Asia; BEI broker code XC).
- A personal-workspace user can save one brokerage selection to SQLite, in table investment_accounts.
- Endpoints: GET /api/investments/brokers, GET /api/investments/account,
  POST /api/investments/account with JSON broker_code=XC.
- Demo workspace may browse but cannot save a personal brokerage choice.
- No credentials, passwords, PINs, RDN numbers, cash movements, holdings,
  investor records, trades or market quotes are read, stored or executed.
- Existing personal transactions, goals and Gmail sync are not modified.

## Catalogue methodology

Sources:
- OJK company directory: https://ojk.go.id/id/kanal/pasar-modal/data-dan-statistik/data-perusahaan-efek/default.aspx
- OJK August 2026 listing: https://ojk.go.id/id/kanal/pasar-modal/data-dan-statistik/data-perusahaan-efek/Pages/Data-Perusahaan-Efek-Agustus-2026.aspx
- BEI daily statistics, 2 November 2026: https://www.idx.co.id/Media/i2zln2nc/ds_261102.pdf
- KSEI securities-company directory: https://web.ksei.co.id/services/participants/brokers?setLocale=id-ID

This is a curated selection, not an exhaustive directory or live licence
status check. Broker licence status and names can change. Check official sources
before real-money use. Values are a static seed, not a real-time OJK API.

## Security and pooled funds

A personal brokerage account is legally registered under its holder.
Selecting a broker does not enable third-party pooled funds or prove that a broker
permits them. Internal allocation ledgers, legal agreements, trade confirmations,
reconciliation and compliance reviews are separate phases. Investments is
only an account setup and portfolio-monitoring foundation now.

## Verification
- Rust tests cover Ajaib default, personal saving, stored selection,
  rejection of unknown providers and demo isolation.
- TypeScript and Vite production build verify the tab and selector.
- Manual browser/mobile visual tests remain to be performed.
