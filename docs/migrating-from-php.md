# Migrating from PHP

Side-by-side mapping from `ibericode/vat` 2.2.2 in PHP to `laravel-rust-vat` in Rust, including every deliberate difference and common migration traps.

## API mapping

| PHP (`ibericode/vat` 2.2.2) | Rust (`laravel-rust-vat` / `laravel-rust-vat-core`) |
| --- | --- |
| `new Countries()` / `foreach ($countries as $k => $v)` | `Countries::new()` / `for (code, name) in Countries::new()` |
| `$countries->hasCountryCode('NL')` | `countries.has_country_code("NL")` |
| `$countries['NL']` | `countries.get("NL")?` |
| `$countries->getCountryCodesInEU()` | `countries.eu_country_codes()` |
| `$countries->isCountryCodeInEU('NL')` | `countries.is_country_code_in_eu("NL")` |
| `$validator->validateVatNumberFormat($vat)` | `validate_vat_number_format(vat)` or `validator.validate_vat_number_format(vat)` |
| `$validator->validateVatNumber($vat)` | `validator.validate_vat_number(vat).await?` |
| `$validator->validateCountryCode($code)` | `validate_country_code(code)` |
| `$validator->validateIpAddress($ip)` | `validate_ip_address(ip)` |
| `new Vies\Client($timeout)` | `HttpViesClient::builder().timeout(Duration::from_secs(timeout)).build()?` |
| `$vies->checkVat($cc, $num)` | `vies.check_vat(cc, num).await?` |
| `$vies->getInfo($cc, $num)` | `vies.get_info(cc, num).await?` |
| `ViesServiceUnavailableException::isTransientFault($s)` | `is_transient_fault(s)` and `err.is_unavailable()` |
| `Rates::RATE_STANDARD` | `RATE_STANDARD` |
| `new Rates($path, $interval, $client)` | `Rates::builder().file_cache(path).refresh_interval(interval).client(client).build()` |
| `$rates->getRateForCountry('NL', 'reduced')` | `rates.get_rate_for_country("NL", "reduced").await?` |
| `$rates->getRateForCountryOnDate('NL', $dt, 'standard')` | `rates.get_rate_for_country_on_date("NL", ts, RATE_STANDARD).await?` |
| `new Geolocator('ip2c.org')` | `Geolocator::from_service_name("ip2c.org")?` |
| `$geolocator->locateIpAddress($ip)` | `geolocator.locate_ip_address(ip).await?` (returns `Option<String>`) |

## Before and after

PHP:

```php
$validator = new Ibericode\Vat\Validator();
if ($validator->validateVatNumberFormat('NL000000000B00')) {
    $valid = $validator->validateVatNumber('NL000000000B00');
}

$rates = new Ibericode\Vat\Rates('/tmp/vat-rates.json');
$rate = $rates->getRateForCountryOnDate('NL', new DateTimeImmutable('2018-01-01'), 'reduced');
```

Rust:

```rust
use jiff::civil::date;
use laravel_rust_vat::{
    HttpRatesClient, HttpViesClient, Rates, Validator, date_to_utc_midnight,
};

async fn check() -> Result<(), Box<dyn std::error::Error>> {
    let validator = Validator::new(HttpViesClient::builder().build()?);
    if validator.validate_vat_number_format("NL000000000B00") {
        let _valid = validator.validate_vat_number("NL000000000B00").await?;
    }

    // Always store file caches in a private, application-owned directory — never in world-writable /tmp.
    let rates = Rates::builder()
        .client(HttpRatesClient::builder().build()?)
        .file_cache("/var/cache/myapp/vat-rates.json")
        .build();
    let _rate = rates
        .get_rate_for_country_on_date("NL", date_to_utc_midnight(date(2018, 1, 1))?, "reduced")
        .await?;
    Ok(())
}
```

## Deliberate differences from PHP

1. **Read-only `Countries` (`countries.immutable`):** PHP implements `ArrayAccess` and throws `Ibericode\Vat\Exception` when callers assign or unset keys. In Rust, `Countries` is an immutable zero-sized type so mutation is impossible at compile time.
2. **Trailing newlines rejected (`validator.vat_format_trailing_newline`):** PHP's `preg_match('/^...$/', ...)` without the `D` modifier accepts a trailing `\n` after an otherwise valid VAT number. Rust rejects trailing newlines and all control characters. Trim input explicitly if your callers may include line endings.
3. **IP syntax validated and responses strictly checked (`geolocation.ip_validation`):** PHP's `IP2Country` interpolates any non-empty string directly into the query string and `IP2C` URL-encodes arbitrary strings. Rust parses the input as an `IpAddr` first and returns `Ok(None)` without issuing an HTTP request when the string is not a valid IP address. Rust also requires `status == "1"` from `IP2C` and maps `"ZZ"` to `Ok(None)` on `IP2Country` (where PHP returns `"ZZ"`).
4. **No runtime WSDL fetch and strict VIES SOAP checks:** `HttpViesClient` posts a static SOAP 1.1 envelope directly to the EC VIES endpoint rather than fetching and disk-caching `checkVatService.wsdl` via `ext-soap`. Responses are parsed with namespace-aware XML validation (`roxmltree`, DTD/XXE rejected), and returned `countryCode` and `vatNumber` must match the requested VAT number.
5. **UTC midnight for `get_rate_for_country`:** Rust evaluates "today" at `00:00:00Z` (UTC); PHP's `new DateTimeImmutable('today')` uses the process's local timezone midnight.
6. **Stricter VAT rates JSON validation:** Rust requires a non-empty rates table and finite rate percentages in `0.0..=100.0` across both remote responses and cache reads; PHP accepts empty `items` arrays and values outside `0..=100`.

## Common migration traps

- **Greece uses `EL` for VAT and `GR` for ISO country codes:** `validate_vat_number_format("EL000000000")` is `true` while `validate_vat_number_format("GR000000000")` is `false`; conversely `Countries::new().is_country_code_in_eu("GR")` is `true` while `"EL"` is `false`.
- **Async network methods:** VIES lookups, rate fetches, and IP geolocation are `async fn` in Rust; format, country, IP, and reverse-charge checks remain synchronous.
- **Empty geolocation result is `None`:** PHP's `IP2C` returns `""` on failure or `"ZZ"`, whereas PHP's `IP2Country` returns `""` on failure and `"ZZ"` verbatim; Rust maps all failed lookups and `"ZZ"` to `Ok(None)`.
