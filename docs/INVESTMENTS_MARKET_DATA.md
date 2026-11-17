# Pennyglide Investments: optional IDX EOD market-data adapter

**Status: IMPLEMENTED BUT DISABLED. No production provider key, license
entitlement, or authenticated IDX data has been used or tested.**

## Implemented

- Optional backend-only HTTPS adapter for the publicly documented api.co.id
  daily-price endpoint: GET https://use.api.co.id/idx/v2/chart/daily/{symbol}
- Vendor documented header: x-api-co-id. Key stays only in the local Rust
  server's process environment; never exposed in JavaScript, SQLite or Excel.
- The feed is OFF until BOTH a private key and explicit vendor data-rights
  acknowledgement are configured. A boolean flag is not legal proof of rights.
- Strict EOD validation: positive whole-rupiah close, matching IDX ticker,
  date not in the future or too old, successful provider response envelope.
  No intraday last-price fallback or fabricated quote.
- During the trading day, a current-day candle cannot be treated as final
  EOD. Optional polling runs hourly between 07:00 and 22:00 WIB on weekdays
  while the Rust backend is running. It catches up the previous completed
  trading session when a laptop boots in the morning, and today's close
  after 18:00 WIB. Calendar holidays are not inferred from weekdays.
- Fetch only distinct actively held IDX tickers, maximum 10 per cycle,
  rotate among more symbols fairly, cooldown 60 minutes, no more than
  2 requests per ticker each day, with a global 400-request monthly ceiling.
- Store EOD quote date, provider ID, receive timestamp and append-only
  history in separate SQLite tables; preserve all manual prices.
- Use newer provider EOD price for valuation only if its date is strictly
  newer than the latest manual quote date. Old quotes cannot overwrite new.
- UI shows source, as-of date, stale (>7 calendar days) and an optional
  Refresh EOD prices action. EOD data is NOT real-time.
- Investment Excel adds Riwayat Harga (10 sheets total) and price
  provenance in the current holdings and company ticker summaries.

## Configuration after independently verifying vendor permission

Confirm with the intended vendor that private local use may include display,
portfolio valuation, cached/derived values, historical retention, and Excel
export. API availability does not itself authorize IDX redistribution.
When legally permitted, add only in the local backend environment:

    PENNYGLIDE_EOD_API_CO_ID_KEY=YOUR_PRIVATE_KEY
    PENNYGLIDE_EOD_LICENSE_CONFIRMED=true
    PENNYGLIDE_EOD_AUTO_REFRESH=true

Restart Rust. Without these, status remains manual_input_only and no
vendor requests occur. With all three values, status is daily_eod_catchup;
omit AUTO_REFRESH=true to use manual EOD refresh only.
Never send the key through ChatGPT or commit it in source control.

## API routes and failure behavior

- GET /api/investments/market-data/status returns provider status, distinct
  held symbols, source/as-of dates, stale markers, mode and quota limits;
  NO secrets are included.
- POST /api/investments/market-data/refresh attempts licensed EOD refresh;
  without configuration, it returns HTTP 409 and makes no network requests.
- Provider errors, outdated responses, unexpected schema, quota exhaustion,
  HTTP errors or missing EOD close do NOT replace stored manual prices or
  investment trades. Input validation fails closed.

## Market-data sources and licensing

BEI offers licensed real-time, delayed and EOD data, with distinct display
and non-display terms (portfolio valuation included in non-display use):
https://www.idx.id/id/produk/layanan-data-bei/
https://www.idx.id/media/auobyarx/idx-catalogue-pricelist-updated-2026.pdf

api.co.id publicly documents its daily endpoint, an API key and free
monthly request quota. Its official IDX-redistributor status and rights for
this exact Pennyglide use have NOT been independently confirmed:
https://api.co.id/api-saham-indonesia/
https://docs.api.co.id/authentication/

BEI publishes registered redistributors including RTI Infokom and
IQ Plus Prima; a contractual direct or reseller alternative remains viable:
https://www.idx.id/id/produk/layanan-data-bei/

TICMIDATA documentation describes EOD-like data generally refreshed
at market close with access under cooperation agreements:
https://doc-api.ticmidata.co.id/

## Remaining verification required

1. Obtain vendor account and inspect written data-rights terms.
2. Verify actual authenticated JSON daily candle shape and price units;
   **only synthetic EOD payloads have been tested**. Unsupported
   responses must leave prices unchanged, not silently guess.
3. Compare closing prices and timestamps with authorized exchange records.
4. Handle stock splits, trading suspensions, market holidays and special
   sessions before relying on EOD prices for real-money performance.
5. Validate Windows UI/mobile visual interactions after user pulls.
6. Do not infer trading rights or legal ownership from data API access.
