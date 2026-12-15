# Security

Trust boundaries, bounded network parsing, XML entity protections, fail-closed VIES behaviour, and application responsibilities for `laravel-rust-vat`.

## What this package enforces

- **Fail-closed VIES verification:** VIES outages, timeouts, HTTP 4xx/5xx responses, SOAP faults, malformed XML, duplicate `<valid>` elements, and missing or non-boolean `<valid>` text never return `Ok(true)` and never pass `VatRule`. Even an HTTP 500 response containing `<valid>true</valid>` is rejected.
- **XXE and DTD rejection:** The VIES SOAP parser explicitly rejects `<!DOCTYPE`, `<!ENTITY`, `<!ATTLIST`, and `<!ELEMENT` declarations, resolves only the five built-in XML entities plus valid non-NUL numeric character references without recursion, and caps element nesting depth (32) and tag count (512).
- **Bounded network I/O:** Every outbound HTTP client enforces finite connect and request timeouts (default 10 seconds), HTTPS by default, streaming response byte caps (64 KiB for VIES, 2 MiB for VAT rates, 16 KiB for geolocation), and strict redirect policies (redirects disabled on VIES SOAP POST; at most 3 HTTPS-only redirects on rates and geolocation GETs).
- **Input validation before outbound calls:** VAT inputs are capped at 64 bytes and matched with linear-time ASCII matchers (rejecting trailing newlines and control characters). SOAP request fields are validated and XML-escaped. Geolocation inputs are parsed as `std::net::IpAddr` before constructing URLs, preventing path traversal and query injection.
- **Atomic file cache writes:** `FileRatesStore` bounds cache reads to 2 MiB, treats corrupt files as missing, and writes updates through an exclusively created temporary file (`create_new`) in the same directory followed by an atomic rename.
- **Memory safety:** Both crates forbid `unsafe` code (`#![forbid(unsafe_code)]`) and deny `unwrap` and `expect` in library code. Four `libFuzzer` targets (`vat_format`, `vies_xml`, `rates_json`, `geolocation_parse`) cover every parser of untrusted input.

## What your application must still do

- **Rate-limit endpoints that call VIES or geolocation:** Prevent unauthenticated users from exhausting EC VIES concurrency quotas (`GLOBAL_MAX_CONCURRENT_REQ` / `MS_MAX_CONCURRENT_REQ`) or triggering `IP_BLOCKED`.
- **Keep audit records for B2B reverse charge:** Persist VIES consultation dates and responses returned by `vies_info` alongside invoices as required by EU VAT rules.
- **Handle transient outages explicitly:** Decide whether `ViesError::ServiceUnavailable` blocks checkout or queues deferred verification; never fall back to assuming a VAT number is valid.
- **Keep `APP_ENV=testing` out of production:** `testing::fake()` refuses to run unless `APP_ENV=testing`, and production deployments must never set that environment value.

## Reporting vulnerabilities

See the [Security policy](../SECURITY.md) for how to report a vulnerability privately and supported version windows. Full threat analysis lives in [design/threat-model.md](../design/threat-model.md).
