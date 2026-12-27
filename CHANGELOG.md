# Changelog

All notable changes to this package. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow the package standards'
versioning rules: while the version is `0.x`, a minor release may break, a patch never does.

## [Unreleased]

## [0.4.0] - 2026-12-27

Requires `laravel-rust` 0.7 (was 0.5).

### Changed

- **Breaking:** requires `laravel-rust` 0.7 (was 0.5).

### Migration from 0.3
Update your dependencies in `Cargo.toml`.
Before:

```toml
[dependencies]
laravel-rust = "0.5"
laravel-rust-vat = "0.3"
```

After:

```toml
[dependencies]
laravel-rust = "0.7"
laravel-rust-vat = "0.4"
```

If you use only `laravel-rust-vat-core`, update it to `"0.4"`. The core crate remains independent of Laravel.

## [0.3.0] - 2026-12-24

Requires `laravel-rust` 0.5 (was 0.4).

### Changed

- **Breaking:** requires `laravel-rust` 0.5 (was 0.4).

### Added

- A Discord community badge, a "Questions and help" contact in the issue chooser and `SUPPORT.md`.

### Fixed

- The install lines and requirement lines in `README.md` and the guides name the current versions.

### Migration from 0.2

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
laravel-rust = "0.4"
laravel-rust-vat = "0.2"
```

After:

```toml
[dependencies]
laravel-rust = "0.5"
laravel-rust-vat = "0.3"
```

If you use only `laravel-rust-vat-core`, update it to `"0.3"`. The core crate remains independent of Laravel.

## [0.2.0] - 2026-12-17

Requires `laravel-rust` 0.4 (was 0.3).

### Changed

- **Breaking:** requires `laravel-rust` 0.4 (was 0.3).

### Migration from 0.1

Update your dependencies in `Cargo.toml`.

Before:

```toml
[dependencies]
laravel-rust = "0.3"
laravel-rust-vat = "0.1"
```

After:

```toml
[dependencies]
laravel-rust = "0.4"
laravel-rust-vat = "0.2"
```

If you use only `laravel-rust-vat-core`, update it to `"0.2"`. The core crate remains independent of Laravel.

## [0.1.1] - 2026-12-15

### Fixed

- describe Rust geolocation and input handling neutrally

## [0.1.0] - 2026-12-15

### Added

- `laravel-rust-vat-core`: framework-free Rust port of `ibericode/vat` 2.2.2 verified against 234 PHP 8.4.27 conformance fixtures:
  - Linear-time ASCII VAT format validation across all 29 EU/VIES prefixes (including `EL` and `XI`) plus ISO country-code and public IP validation matching PHP `filter_var(..., FILTER_FLAG_NO_PRIV_RANGE | FILTER_FLAG_NO_RES_RANGE)`.
  - Fail-closed EC VIES SOAP 1.1/1.2 client (`HttpViesClient`, `MockViesClient`, `ViesClient`) with namespace-aware XXE-safe XML parsing (`roxmltree`, DTD/XXE rejected), response identity verification, bounded timeouts/sizes, and transient fault classification (`MS_UNAVAILABLE`, `SERVICE_UNAVAILABLE`, `TIMEOUT`, `MS_MAX_CONCURRENT_REQ`, `GLOBAL_MAX_CONCURRENT_REQ`, `IP_BLOCKED`).
  - Historical EU VAT rate lookups by country and date (`Rates`, `HttpRatesClient`, `FileRatesStore`, `StaticRatesClient`) with atomic `0600` file caching, symlink refusal, semantic rate validation (`0.0..=100.0`), stale-fallback recovery, and bounded `stale_ttl`.
  - Immutable `Countries` table (249 ISO-3166-1-alpha2 entries plus `XI`, 34 upstream EU codes), preliminary EU B2B reverse-charge helper (`is_eu_reverse_charge`, `vat_prefix_to_country_code`), and IP geolocation (`Geolocator`, `HttpIp2cClient`, `HttpIp2CountryClient`).
  - Four `libFuzzer` targets (`vat_format`, `vies_xml`, `rates_json`, `geolocation_parse`) and a repository-wide synthetic-data scan test.
- `laravel-rust-vat`: Laravel for Rust 0.3 adapter providing `VatConfig` (`VAT_*` env section), `VatServiceProvider`, `VatService`, `VatRule` (format and fail-closed VIES existence validation), size-bounded `CacheRatesStore`, and per-application `testing::fake()` guarded by `APP_ENV=testing`.
- Complete package documentation (`docs/`), threat model (`design/threat-model.md`), and PHP migration guide (`docs/migrating-from-php.md`).

### Changed

- Deliberate safety differences from `ibericode/vat` 2.2.2: compile-time immutable `Countries`, rejection of trailing newlines in VAT numbers, `IpAddr` validation prior to geolocation HTTP requests, strict `IP2C` status and `IP2Country` `"ZZ"` handling, static SOAP envelope without runtime WSDL fetch plus VIES response identity matching, UTC midnight for daily rate lookups, and strict rate JSON validation (`0.0..=100.0`, non-empty table).
