# Troubleshooting

Diagnose common failures with VIES outages, VAT prefix mismatches, rate cache errors, and test-fake environment checks.

## VIES returns `ViesError::ServiceUnavailable` or HTTP 503

- **Symptom:** `validate_vat_number` fails with `ViesError::ServiceUnavailable { message: "MS_UNAVAILABLE", .. }`, or `VatRule::new().check_existence().abort_on_vies_error()` returns HTTP 503.
- **Cause:** The EU member state's national VIES node is down, throttled (`MS_MAX_CONCURRENT_REQ` / `GLOBAL_MAX_CONCURRENT_REQ`), timed out, or blocking the caller IP.
- **Fix:** Check `err.is_unavailable()` and retry with exponential backoff or defer verification in a background job. Never treat a VIES error as a valid VAT number.

## Greek VAT numbers fail format validation

- **Symptom:** `validate_vat_number_format("GR000000000")` returns `false` and VIES is never called.
- **Cause:** EC VIES uses the VAT prefix `EL` for Greece, not its ISO-3166-1-alpha2 code `GR`.
- **Fix:** Require `EL` prefixes for Greek VAT numbers (for example `EL000000000`), and map `EL` to `GR` when looking up country names or EU membership in `Countries`.

## `VatError::RateNotFound` on historical dates

- **Symptom:** `get_rate_for_country_on_date` returns `VatError::RateNotFound`.
- **Cause:** The requested timestamp precedes the earliest `effective_from` entry for that country in the loaded rates dataset.
- **Fix:** Confirm the date is within the dataset's historical coverage, or supply an earlier `Period` in your rates source.

## `ConfigError` at application boot

- **Symptom:** `Application::boot()` fails with `VIES endpoint must use https` or `rates_stale_ttl must be greater than or equal to rates_refresh_interval`.
- **Cause:** `VatConfig::validate()` rejects plain `http://` URLs, zero timeouts, unknown `VAT_GEOLOCATION_SERVICE` names, and stale TTLs shorter than the refresh interval.
- **Fix:** Use `https://` URLs in `VAT_VIES_ENDPOINT` and `VAT_RATES_URL`, ensure `VAT_RATES_STALE_TTL >= VAT_RATES_REFRESH_INTERVAL`, and set `VAT_GEOLOCATION_SERVICE` to `ip2c.org` or `ip2country.info`.

## `testing::fake()` returns HTTP 500 error

- **Symptom:** Calling `laravel_rust_vat::testing::fake().await` returns an error mentioning `APP_ENV=testing`.
- **Cause:** Installing the in-process fake is intentionally blocked outside `APP_ENV=testing` so test doubles cannot bypass VIES verification in production.
- **Fix:** Configure your test application with `.with_env("APP_ENV", "testing")`.

## Frequently asked questions

### Does `validate_vat_number_format` check national check digits?

No. To maintain parity with `ibericode/vat` 2.2.2, `validate_vat_number_format` validates prefix and syntax rules only. Use `validate_vat_number` (VIES) to verify that a tax authority has issued the number.

### What happens if `ibericode/vat-rates` is down while my cache is expired?

If a readable cached rates table already exists in `FileRatesStore` or `CacheRatesStore` (within `VAT_RATES_STALE_TTL`), `Rates` logs a warning and serves the stale table rather than failing rate lookups.
