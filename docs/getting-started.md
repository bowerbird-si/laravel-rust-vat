# Getting started

Install `laravel-rust-vat` in a Laravel for Rust application or use `laravel-rust-vat-core` standalone, register the service provider, and validate your first EU VAT number.

## Prerequisites

- Rust 1.99 or newer (edition 2024)
- Laravel for Rust 0.3 (when using `laravel-rust-vat`; not needed for `laravel-rust-vat-core`)

## Install

Add the crate from Git before the first crates.io release:

```shellscript
cargo add --git https://github.com/bowerbird-si/laravel-rust-vat laravel-rust-vat
```

For a framework-free binary or library, depend on `laravel-rust-vat-core` instead:

```shellscript
cargo add --git https://github.com/bowerbird-si/laravel-rust-vat laravel-rust-vat-core
```

## Minimal example

Validate EU VAT syntax, check EU membership and B2B reverse charge, and query a rate table without touching the network:

```rust
use laravel_rust_vat::{
    Countries, VatRule, is_eu_reverse_charge, parse_rates_response, parse_vat_number,
    validate_vat_number_format, vat_prefix_to_country_code,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert!(validate_vat_number_format("NL000000000B00"));
    assert!(!validate_vat_number_format("GR000000000")); // Greece uses EL for VAT

    let (prefix, _number) = parse_vat_number("de000000000").ok_or("invalid VAT format")?;
    let buyer_country = vat_prefix_to_country_code(&prefix);
    let countries = Countries::new();
    assert!(countries.is_country_code_in_eu(buyer_country));
    assert!(is_eu_reverse_charge("NL", buyer_country, true));

    let payload = br#"{"items":{"NL":[{"effective_from":"2019-01-01","rates":{"standard":21.0,"reduced":9.0}}]}}"#;
    let table = parse_rates_response(payload)?;
    let nl_standard = table["NL"][0].rate("standard")?;
    assert_eq!(nl_standard, 21.0);

    let _rule = VatRule::new().countries(["NL", "DE"]);
    Ok(())
}
```

## Register the service provider

In a Laravel for Rust 0.3 application, register `VatServiceProvider` once when configuring your `Application`:

```rust
use laravel::Application;
use laravel_rust_vat::VatServiceProvider;

fn build_app() -> Result<Application, Box<dyn std::error::Error>> {
    let app = Application::configure()
        .with_providers(|providers| {
            providers.add(VatServiceProvider::new());
        })
        .try_create()?;
    Ok(app)
}
```

`VatServiceProvider` loads `VatConfig` from `VAT_*` environment variables, validates all URLs and timeouts at boot, and registers `VatService` as a singleton backed by Laravel's cache store.

## Next

- [Validation and VIES](validation.md) for `VatRule`, VIES existence checks, and error handling
- [EU VAT rates](rates.md) for historical lookups, file caching, and Laravel cache integration
- [Cookbook](cookbook.md) for checkout, reverse-charge, and test-fake recipes
