# ADR 0001: Crate layout, licences, and async/trait design

## Context

`laravel-rust-vat` is a Rust port of `ibericode/vat` v2.2.2 for Laravel for Rust 0.3, developed in
tandem with `laravel-go-vat` (which shares `conformance/fixtures` and `parity.toml` ability IDs).

## Decisions

### 1. Two-crate workspace

- `crates/laravel-rust-vat-core`: framework-free library containing `Countries`, `Validator`,
  `ViesClient` / `HttpViesClient`, `Rates` / `Period` / `RatesClient` / `HttpRatesClient` /
  `RatesStore` / `FileRatesStore` / `MemoryRatesStore`, `Geolocator` / `Ip2cClient` /
  `Ip2CountryClient`, and EU B2B reverse-charge helpers.
- `crates/laravel-rust-vat`: thin Laravel for Rust 0.3 adapter re-exporting `laravel-rust-vat-core`
  and providing `VatRule` (implementing `laravel::validation::ValidationRule`), `VatConfig`,
  `VatServiceProvider`, `CacheRatesStore` (backed by Laravel's cache store), and test helpers.

### 2. Compound licence (`MIT AND Unicode-3.0`)

`ibericode/vat` v2.2.2's `src/Countries.php` embeds 249 English region names sourced from
`symfony/intl` 6.3 (`Resources/data/regions/en.php`), which is generated from ICU 74.1 (CLDR) under
`Unicode-3.0`, plus `XI => Northern Ireland`.

Therefore:
- `crates/laravel-rust-vat-core/Cargo.toml` declares `license = "MIT AND Unicode-3.0"` and ships
  `LICENSES/Unicode-3.0.txt` and `NOTICE`.
- `crates/laravel-rust-vat/Cargo.toml` stays `license = "MIT"` (it depends on the core crate rather
  than bundling the data table itself).
- Root `LICENSES/Unicode-3.0.txt` and `NOTICE` preserve the exact `ibericode/vat` MIT notice,
  `symfony/intl` MIT notice, and Unicode License v3 text.

### 3. Linear-time parsers and pluggable I/O traits

- All 29 VAT number format rules are implemented as allocation-free linear-time ASCII matchers
  instead of a backtracking regex engine.
- VIES SOAP, VAT rates fetching, and IP geolocation expose async traits (`ViesClient`, `RatesClient`,
  `RatesStore`, `GeolocatorClient`) alongside `reqwest`-backed HTTP implementations and pure XML/JSON/text
  parsing functions. Unit and conformance tests use deterministic mocks and recorded synthetic
  responses; tests never contact live external services.
- All public error enums and option/response structs are `#[non_exhaustive]` per `STANDARDS.md`
  section 15.

### 4. Deliberate differences from PHP

1. **Trailing newline rejection (`validator.vat_format_trailing_newline`):** PHP's `preg_match('/^...$/', ...)`
   accepts a trailing `\n`. Rust rejects trailing newlines and control characters.
2. **Compile-time immutability (`countries.immutable`):** Rust exposes a read-only static country
   table rather than throwing a runtime exception on `offsetSet`/`offsetUnset`.
3. **IP validation before geolocation HTTP calls (`geolocation.ip_validation`):** Non-IP strings are
   rejected before constructing outbound URLs to prevent path or query injection.
4. **No runtime WSDL fetch:** `HttpViesClient` posts a static SOAP 1.1 envelope directly to the EC
   VIES endpoint instead of fetching and disk-caching `checkVatService.wsdl` at runtime.
