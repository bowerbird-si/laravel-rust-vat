# Threat model

`laravel-rust-vat` parses untrusted user input (VAT numbers, country codes, IP addresses) and untrusted
network responses (European Commission VIES SOAP XML, remote VAT rates JSON, and IP geolocation replies),
and influences tax and invoicing decisions (VAT validity and B2B reverse-charge eligibility).

## Assets and security goals

1. **Tax decision integrity:** A VIES outage, timeout, malformed XML reply, or missing `<valid>` field
   must never be treated as a valid VAT number. Every failure path fails closed.
2. **Process availability and memory safety:** Untrusted XML, JSON, text, and HTTP responses must not
   trigger out-of-memory conditions, unbounded reads, XML entity expansion (billion laughs / XXE),
   slowloris hangs, or panics (`#![forbid(unsafe_code)]`, `unwrap`/`expect` denied in library code).
3. **Outbound request safety:** User-supplied VAT numbers and IP addresses must not inject XML tags,
   URL path segments, query parameters, or redirect chains into outbound HTTP requests.
4. **Cache file integrity:** Local rate caches must be written atomically, parsed defensively against
   corrupt or oversized payloads, and must not follow symlink traps when writing temp files.
5. **Privacy of test and log data:** Logs never emit full raw remote responses or untrusted payloads;
   tests and fixtures use only provably unassignable synthetic VAT numbers and RFC 5737 / RFC 3849
   documentation IP addresses.

## Trust boundaries and mitigations

### 1. User input to `Validator` and `VatRule`

- **Threats:** oversized strings causing CPU/memory DoS; trailing newline bypass (`DE000000000\n`
  matches PHP's PCRE `$` anchor); non-ASCII homoglyphs; XML injection if raw input reaches VIES.
- **Mitigations:**
  - Cap VAT input length (max 64 bytes) and IP input length (max 128 bytes) before parsing.
  - Strict full-string byte/character validation without PCRE `$` trailing-newline matching; any
    trailing `\n` or control character is rejected.
  - No regex backtracking engine needed: all 29 member-state format rules are implemented as
    linear-time hand-written ASCII matchers (`O(n)` guaranteed).
  - `validate_vat_number` short-circuits on format failure and never sends unvalidated strings to VIES.
  - `VatRule` (Laravel validation rule) rejects non-string values, fails closed on VIES errors or
    outages (never passes validation on VIES unavailability), and logs only structured error categories.

### 2. EC VIES SOAP client (`ViesClient` / `HttpViesClient`)

- **Threats:** XXE / DTD entity expansion in SOAP XML; unbounded response bodies; slow or hung
  connections; spoofed or malformed `<valid>` elements; misclassifying transient VIES outages as
  either "valid" or permanent "invalid"; XML injection in SOAP request body; SSRF via redirects.
- **Mitigations:**
  - Default endpoint is `https://ec.europa.eu/taxation_customs/vies/services/checkVatService`
    (HTTPS only by default; custom endpoints require explicit opt-in via builder, primarily for tests).
  - Redirects disabled (`Policy::none()`) on VIES SOAP POST requests to prevent redirect-based SSRF
    or method downgrade.
  - Connect and total request timeouts bounded (default 10 seconds, configurable).
  - Response body read in bounded chunks with a hard byte cap (default 64 KiB, configurable).
  - Request construction rejects any `country_code` outside 2 ASCII uppercase letters and any
    `vat_number` containing control chars or non-ASCII/invalid characters, AND XML-escapes all
    interpolated text.
  - XML parser (`quick-xml` streaming pull parser) never resolves external entities and explicitly
    rejects any `<!DOCTYPE` or `<!ENTITY` declaration with `ViesError::MalformedResponse`.
  - `<valid>` element must be present and strictly equal to `"true"` or `"false"` (trimmed); missing
    or unexpected values return `ViesError::MalformedResponse`.
  - SOAP `<Fault>` strings (and HTTP 429/502/503/504 responses) are classified using the 6 upstream
    transient markers (`MS_UNAVAILABLE`, `SERVICE_UNAVAILABLE`, `TIMEOUT`, `MS_MAX_CONCURRENT_REQ`,
    `GLOBAL_MAX_CONCURRENT_REQ`, `IP_BLOCKED`) into `ViesError::ServiceUnavailable`; other faults map
    to `ViesError::Fault`. Neither is ever converted into `Ok(true)` or `Ok(false)`.

### 3. VAT rates client and cache (`Rates`, `HttpRatesClient`, `FileRatesStore`, `CacheRatesStore`)

- **Threats:** oversized or malformed remote JSON; `NaN`/`Infinity`/negative rates corrupting tax
  math; corrupt or malicious local cache files; temp-file race or leftover `.tmp` files; remote
  outage taking down checkout when a stale cache exists.
- **Mitigations:**
  - Default remote URL is `https://raw.githubusercontent.com/ibericode/vat-rates/master/vat-rates.json`.
  - Bounded connect + request timeouts (default 10 seconds), max redirects 3 (HTTPS-only by default),
    hard response size limit (default 2 MiB, configurable).
  - Parser validates every country key (non-empty ASCII), every `effective_from` timestamp/date, and
    every rate value (`f64::is_finite()` and `>= 0.0` and `<= 100.0`).
  - `FileRatesStore` bounds cache file read size (2 MiB), treats unreadable/corrupt cache files as
    missing (triggering re-fetch), and writes updates via an exclusively created temp file (`create_new`)
    in the parent directory followed by atomic `rename`.
  - On remote `ClientException`, `Rates` falls back to a previously loaded stale cache if one exists,
    and otherwise propagates the error.

### 4. IP geolocation (`Geolocator`, `Ip2cClient`, `Ip2CountryClient`)

- **Threats:** URL path traversal / query injection when untrusted strings are passed to
  `locate_ip_address` (e.g., `../../admin` or `192.0.2.1&extra=1`); SSRF against private/internal
  IPs or via redirects; oversized or spoofed responses returning non-country strings.
- **Mitigations:**
  - `locate_ip_address` validates the input with `std::net::IpAddr::from_str` before building any
    outbound URL. Empty or non-IP strings return `Ok(None)` without making an HTTP request.
  - Bound response size (default 16 KiB), timeouts (default 10 seconds), and max redirects (3).
  - Validate returned country code is exactly 2 ASCII uppercase letters and not `"ZZ"`; otherwise
    return `Ok(None)`.

## Fuzz targets

The workspace includes `cargo-fuzz` targets under `fuzz/fuzz_targets/` with committed seed corpora:

1. `vat_format`: exercises `Validator::validate_vat_number_format`, `validate_country_code`, and
   `validate_ip_address` on arbitrary bytes.
2. `vies_xml`: exercises SOAP XML response and fault parsing on arbitrary bytes (including DTD/XXE
   and deeply nested elements).
3. `rates_json`: exercises `parse_rates_response` and `FileRatesStore` cache JSON deserialization
   on arbitrary bytes.
4. `geolocation_parse`: exercises `IP2C` semicolon-line and `IP2Country` JSON response parsers on
   arbitrary bytes.

## Application responsibilities

Applications using `laravel-rust-vat` remain responsible for:

- Applying rate limits to endpoints that trigger live VIES or geolocation lookups.
- Deciding whether a transient `ViesError::ServiceUnavailable` blocks checkout or queues deferred
  verification (never silently marking the VAT number as valid).
- Storing VIES consultation timestamps/responses for tax audit trails when applying B2B reverse charge.
- Configuring HTTPS endpoints and appropriate timeouts for their deployment environment.
