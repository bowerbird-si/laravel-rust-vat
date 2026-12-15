//! EU VAT validation, VIES verification, cached EU VAT rates, country helpers, and IP geolocation
//! for Laravel for Rust.
//!
//! Rust port of [`ibericode/vat`](https://github.com/ibericode/vat) v2.2.2.
//! Community package, not affiliated with Laravel.
//!
//! ```
//! use laravel_rust_vat::{Countries, VatRule, is_eu_reverse_charge, validate_vat_number_format};
//!
//! let countries = Countries::new();
//! assert!(countries.is_country_code_in_eu("NL"));
//! assert!(validate_vat_number_format("NL000000000B00"));
//! assert!(is_eu_reverse_charge("NL", "DE", true));
//! let _rule = VatRule::new().countries(["NL", "DE"]);
//! ```

pub mod cache_store;
pub mod config;
pub mod provider;
pub mod rule;
pub mod service;
pub mod testing;

pub use laravel_rust_vat_core::*;

pub use crate::cache_store::CacheRatesStore;
pub use crate::config::{
    ConfigError, DEFAULT_RATES_CACHE_KEY, DEFAULT_RATES_STALE_TTL, DEFAULT_VALIDATION_MESSAGE, VatConfig,
};
pub use crate::provider::VatServiceProvider;
pub use crate::rule::VatRule;
pub use crate::service::VatService;

/// Returns the version of `laravel-rust-vat`.
///
/// ```
/// assert!(!laravel_rust_vat::version().is_empty());
/// ```
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
