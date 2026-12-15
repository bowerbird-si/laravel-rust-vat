# EU VAT rates

Fetch EU member-state VAT rates from `ibericode/vat-rates`, query standard and reduced rates on any historical date, and persist caches to disk or Laravel's cache store with stale-cache fallback.

## Querying rates

`Rates` resolves the newest period whose `effective_from` timestamp is less than or equal to the requested date:

```rust
use std::collections::BTreeMap;

use jiff::civil::date;
use laravel_rust_vat::{
    Period, RATE_STANDARD, Rates, RatesTable, StaticRatesClient, date_to_utc_midnight,
};

async fn lookup_rates(table: RatesTable) -> Result<(f64, f64), laravel_rust_vat::VatError> {
    let rates = Rates::builder()
        .client(StaticRatesClient::with_table(table))
        .build();

    let standard = rates
        .get_rate_for_country_on_date("NL", date_to_utc_midnight(date(2025, 1, 1))?, RATE_STANDARD)
        .await?;
    let reduced = rates
        .get_rate_for_country_on_date("NL", date_to_utc_midnight(date(2018, 1, 1))?, "reduced")
        .await?;
    Ok((standard, reduced))
}
```

Use `get_rate_for_country(country, level)` or `get_standard_rate_for_country(country)` to query as of today at UTC midnight.

### Rate error variants

- `VatError::InvalidCountryCode(code)` — the country code has no entries in the loaded rate table.
- `VatError::RateNotFound { country, date }` — `date` precedes the earliest `effective_from` period for `country`.
- `VatError::InvalidRateLevel(level)` — the resolved `Period` does not define `level` (for example `"super_reduced"` in a country without one).
- `VatError::Client(ClientError)` — fetching remote rates failed and no readable stale cache was available.

## Caching and stale fallback

`Rates` checks caches in order:

1. In-memory table loaded for this `Rates` instance.
2. Persistent `RatesStore` (`FileRatesStore`, `MemoryRatesStore`, `NoopRatesStore`, or `CacheRatesStore`). If the stored entry is readable and younger than `refresh_interval` (default 12 hours), it is used immediately with no HTTP call.
3. Remote `RatesClient` (`HttpRatesClient` by default, fetching `https://raw.githubusercontent.com/ibericode/vat-rates/master/vat-rates.json`).

If the cached entry is stale (older than `refresh_interval`) and the remote fetch fails with `ClientError`, `Rates` serves the stale cached table instead of failing checkout. If the cache is missing or corrupt and the remote fetch fails, `VatError::Client` is returned.

### File cache (core crate)

`FileRatesStore` writes the same JSON cache format as PHP `ibericode/vat` using an exclusively created temporary file in the same directory followed by an atomic rename:

```rust
use std::time::Duration;
use laravel_rust_vat::{HttpRatesClient, Rates};

fn build_file_cached_rates() -> Result<Rates, laravel_rust_vat::ClientError> {
    let client = HttpRatesClient::builder().build()?;
    Ok(Rates::builder()
        .client(client)
        .file_cache("/var/cache/app/vat-rates.json")
        .refresh_interval(Duration::from_secs(12 * 3600))
        .build())
}
```

### Laravel cache store (adapter crate)

`VatServiceProvider` wires `Rates` to `CacheRatesStore`, which stores `CachedRates` (the table plus its `fetched_at` timestamp) in Laravel's cache with TTL `VAT_RATES_STALE_TTL` (default 7 days). Keeping `VAT_RATES_STALE_TTL >= VAT_RATES_REFRESH_INTERVAL` preserves stale-cache fallback across temporary upstream outages.

## Configuration reference

| Env var | `VatConfig` field | Default |
| --- | --- | --- |
| `VAT_VIES_ENDPOINT` | `vies_endpoint` | `https://ec.europa.eu/taxation_customs/vies/services/checkVatService` |
| `VAT_VIES_TIMEOUT` | `vies_timeout` | `10` (seconds) |
| `VAT_VIES_MAX_RESPONSE_BYTES` | `vies_max_response_bytes` | `65536` (64 KiB) |
| `VAT_RATES_URL` | `rates_url` | `https://raw.githubusercontent.com/ibericode/vat-rates/master/vat-rates.json` |
| `VAT_RATES_TIMEOUT` | `rates_timeout` | `10` (seconds) |
| `VAT_RATES_MAX_BYTES` | `rates_max_bytes` | `2097152` (2 MiB) |
| `VAT_RATES_REFRESH_INTERVAL` | `rates_refresh_interval` | `43200` (12 hours) |
| `VAT_RATES_CACHE_STORE` | `rates_cache_store` | `None` (default Laravel cache store) |
| `VAT_RATES_CACHE_KEY` | `rates_cache_key` | `"laravel_rust_vat:rates"` |
| `VAT_RATES_STALE_TTL` | `rates_stale_ttl` | `604800` (7 days) |
| `VAT_GEOLOCATION_SERVICE` | `geolocation_service` | `"ip2c.org"` (`"ip2country.info"` also accepted) |
| `VAT_GEOLOCATION_TIMEOUT` | `geolocation_timeout` | `10` (seconds) |
| `VAT_GEOLOCATION_MAX_BYTES` | `geolocation_max_bytes` | `16384` (16 KiB) |
| `VAT_VALIDATION_MESSAGE` | `validation_message` | `"The :attribute must be a valid EU VAT number."` |
