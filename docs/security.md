# Security

Trust boundaries, bounded network parsing, XML entity protections, fail-closed VIES behaviour, and application responsibilities for `laravel-rust-vat`.

## What this package enforces

- **Fail-closed VIES verification:** VIES outages, timeouts, non-2xx HTTP responses, SOAP faults, malformed XML, unexpected namespaces, duplicate fields, mismatched `countryCode`/`vatNumber` identities, and missing or non-`xsd:boolean` `<valid>` text never return `Ok(true)` and never pass `VatRule`. Even an HTTP 500 response containing `<valid>true</valid>` is rejected.
- **Namespace-aware XXE-safe XML parsing:** The VIES SOAP parser uses `roxmltree` with `allow_dtd: false` and `nodes_limit: 512`, enforces a single SOAP 1.1/1.2 `Envelope`, at most one leading `Header` (rejecting unsupported `mustUnderstand` blocks), and a single `Body` containing either a SOAP `Fault` or an EC VIES `checkVatResponse` (`urn:ec.europa.eu:taxud:vies:services:checkVat:types`) with namespace-qualified child fields. It rejects nested elements or comments inside scalar fields such as `<valid>`, applies XML Schema whitespace rules (`0x20`, `0x09`, `0x0A`, `0x0D`) to `xsd:boolean`, and caps element nesting depth (32).
- **Bounded network I/O and redirect isolation:** Every outbound HTTP client enforces finite connect and request timeouts (default 10 seconds), HTTPS by default, `status.is_success()` checks before parsing, streaming response byte caps (64 KiB for VIES, 2 MiB for VAT rates, 16 KiB for geolocation), and strict redirect policies (redirects disabled on VIES SOAP POST; at most 3 same-origin HTTPS-only redirects on rates and geolocation GETs).
- **Input validation before outbound calls:** VAT inputs are capped at 64 bytes and matched with linear-time ASCII matchers (rejecting trailing newlines and control characters). SOAP request fields are validated and XML-escaped. Geolocation inputs are parsed as `std::net::IpAddr` before constructing URLs, preventing path traversal and query injection.
- **Hardened rate caches and bounded stale fallback:** `FileRatesStore` bounds reads to 2 MiB on the opened handle, refuses symlinks, writes atomically with `0600` permissions on Unix via `create_new` + `rename`, and validates loaded tables with `validate_rates_table`. `CacheRatesStore` checks `max_bytes` (2 MiB default) before JSON deserialization and runs `validate_rates_table` on every read (treating corrupt or out-of-range entries as misses); because Laravel's cache `Repository::get::<String>` allocates the stored string before returning it, deployments must use a trusted cache backend with backend-level entry size limits. `Rates` tracks fetch timestamps in memory, rejects implausibly future timestamps, retries after outages, and enforces `stale_ttl` on every stale read.
- **Log-safe public error formatting:** Public error `Display` outputs sanitize control characters and Unicode line/paragraph separators and cap embedded details at 128 bytes (including `"..."`).
- **Memory safety:** Both crates forbid `unsafe` code (`#![forbid(unsafe_code)]`) and deny `unwrap` and `expect` in library code. Four `libFuzzer` targets (`vat_format`, `vies_xml`, `rates_json`, `geolocation_parse`) cover every parser of untrusted input.

## What your application must still do

- **Place `FileRatesStore` in a private, application-owned directory, and use a trusted Laravel cache backend:** Never point `FileRatesStore` at a world-writable shared directory such as `/tmp`, and configure backend-level entry size limits on shared Laravel cache stores (such as Redis) to cap allocation prior to `Repository::get`.
- **Rate-limit endpoints that call VIES or geolocation:** Prevent unauthenticated users from exhausting EC VIES concurrency quotas (`GLOBAL_MAX_CONCURRENT_REQ` / `MS_MAX_CONCURRENT_REQ`) or triggering `IP_BLOCKED`.
- **Keep audit records and bind VAT identity for B2B reverse charge:** Verify that the VIES-validated VAT number belongs to the buyer (including prefix-to-country checks via `vat_prefix_to_country_code`), apply goods/services territorial rules (note `is_eu_reverse_charge` is a preliminary check), and persist VIES consultation dates and responses returned by `vies_info` alongside invoices.
- **Handle transient outages explicitly:** Decide whether `ViesError::ServiceUnavailable` blocks checkout or queues deferred verification; never fall back to assuming a VAT number is valid.
- **Keep `APP_ENV=testing` out of production:** `testing::fake()` refuses to run unless `APP_ENV=testing`, and production deployments must never set that environment value.

## Reporting vulnerabilities

See the [Security policy](../SECURITY.md) for how to report a vulnerability privately and supported version windows. Full threat analysis lives in [design/threat-model.md](../design/threat-model.md).
