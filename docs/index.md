# laravel-rust-vat

Rust port of [`ibericode/vat`](https://github.com/ibericode/vat) for EU VAT number validation, VIES verification, cached EU VAT rates, country helpers, and IP geolocation.

Use `laravel-rust-vat` with Laravel for Rust 0.4, or depend directly on `laravel-rust-vat-core` for framework-free Rust services, CLI tools, and queue workers.

| If you want to... | Read |
| --- | --- |
| Install the crate and run your first check | [Getting started](getting-started.md) |
| Validate EU VAT numbers and query EC VIES | [Validation and VIES](validation.md) |
| Fetch, cache, and look up EU VAT rates by date | [EU VAT rates](rates.md) |
| Check EU membership, reverse charge, and IP country | [Countries and geolocation](countries-and-geolocation.md) |
| Copy end-to-end recipes for checkout and testing | [Cookbook](cookbook.md) |
| Move code from `ibericode/vat` in PHP | [Migrating from PHP](migrating-from-php.md) |
| Diagnose VIES outages, rate errors, and config issues | [Troubleshooting](troubleshooting.md) |
| Review trust boundaries, limits, and XML safety | [Security](security.md) |

Community package, not affiliated with Laravel.
