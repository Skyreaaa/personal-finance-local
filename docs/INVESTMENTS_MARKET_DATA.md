# Pennyglide Investments: IDX market data integration plan

Status at 2026-11-17: research and application readiness only.
NO real-time, delayed, or EOD API feed is currently connected.

## Live capability

- Backend status endpoint GET /api/investments/market-data/status reports
  provider=manual and live_quotes_enabled=false, plus distinct active
  tickers and last manual quote dates.
- All portfolio prices currently come from manual user input; every quote
  revision is recorded in investment_quote_history.
- An older quote as-of date cannot overwrite a newer price.
- Pennyglide does not scrape Ajaib, store brokerage logins, or provide a
  fabricated real-time API connection.

## Official and provider evidence

IDX / BEI provides licensed real-time, delayed, and end-of-day feeds:
https://www.idx.id/id/produk/layanan-data-bei/

IDX lists redistributors including PT RTI Infokom, PT IQ Plus Prima,
Perum LKBN Antara, and IDX Solusi Teknologi Informasi:
https://www.idx.id/id/produk/layanan-data-bei/

BEI's 2026 catalogue describes portfolio valuation under Non-Display
Category 2, but this classification is NOT a blanket right to display or
redistribute prices. Confirm terms for the actual private web dashboard:
https://www.idx.id/media/auobyarx/idx-catalogue-pricelist-updated-2026.pdf

TICMIDATA documents Indonesian-market API endpoints, with daily data
generally refreshed at end of day; access is governed by an agreement:
https://doc-api.ticmidata.co.id/

ICE advertises IDX streaming and historical feeds for enterprise clients,
but license, actual latency and affordability are not yet verified:
https://developer.ice.com/fixed-income-data-services/catalog/indonesia-stock-exchange-idx

## Recommended sequence

1. Licensed delayed / end-of-day pilot (priority). Verify contractual rights
   to display, calculate P/L, cache and export derived values, plus feed
   latency and ticker coverage for BBCA, BMRI, etc.
2. Confirm exact provider API schema, authentication, IDR price units,
   source timezone, exchange time, corporate-action adjustment,
   bandwidth limits and commercial pricing.
3. Keep secrets in Windows Credential Manager or local environment
   configuration, not frontend JavaScript, GitHub or Excel.
4. Fetch only distinct tickers with active holdings. Deduplicate requests
   where several investors own the same company.
5. Persist provider ID, exchange timestamp, receive timestamp, entitlement
   (live, delayed, EOD), and quote status with conservative stale flags.
6. Validate quotes against trusted licensed samples before using them in
   unrealized P/L. Failed refresh must not overwrite last-known prices.
7. Optional real-time upgrade after entitlement, latency, cost and
   demand justify it. Do not claim real-time from end-of-day data.

## Intended adapter boundary

MarketProvider: authenticated retrieval for unique active IDX tickers,
validated symbol and currency, timeout and retry policy.

QuoteCache: last quote price, as-of time, source, market state and staleness,
with no regression from older responses.

ValuationEngine: the existing exact per-investor share and cost-basis math;
only the verified quote input changes, never the trade ledger.

A data subscription does not legalize holding third-party funds in a
personal brokerage account. Consult the broker and applicable regulation.
