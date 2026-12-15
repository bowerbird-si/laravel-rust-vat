//! Framework-free EU VAT number validation, VIES verification, EU VAT rates, country helpers,
//! and IP geolocation.
//!
//! Rust port of [`ibericode/vat`](https://github.com/ibericode/vat) v2.2.2.
//! Community package, not affiliated with Laravel.
//!
//! ```
//! use laravel_rust_vat_core::{
//!     Countries, is_eu_reverse_charge, validate_country_code, validate_vat_number_format,
//! };
//!
//! let countries = Countries::new();
//! assert!(countries.is_country_code_in_eu("NL"));
//! assert!(validate_country_code("DE"));
//! assert!(validate_vat_number_format("NL000000000B00"));
//! assert!(is_eu_reverse_charge("NL", "DE", true));
//! ```

pub mod countries;
pub mod error;
pub mod geolocation;
pub mod rates;
pub mod validator;
pub mod vies;

pub use crate::countries::{Countries, is_eu_reverse_charge, vat_prefix_to_country_code};
pub use crate::error::{ClientError, VatError, ViesError};
pub use crate::geolocation::{
    DEFAULT_GEOLOCATION_MAX_BYTES, DEFAULT_GEOLOCATION_MAX_REDIRECTS, DEFAULT_GEOLOCATION_TIMEOUT,
    DEFAULT_IP2C_BASE_URL, DEFAULT_IP2COUNTRY_BASE_URL, GeolocationService, Geolocator, GeolocatorClient,
    HttpIp2CountryClient, HttpIp2cClient, parse_ip2c_response, parse_ip2country_response,
};
pub use crate::rates::{
    CachedRates, Clock, DEFAULT_RATES_MAX_BYTES, DEFAULT_RATES_MAX_REDIRECTS, DEFAULT_RATES_TIMEOUT,
    DEFAULT_RATES_URL, DEFAULT_REFRESH_INTERVAL, FileRatesStore, FixedClock, HttpRatesClient,
    HttpRatesClientBuilder, MemoryRatesStore, NoopRatesStore, Period, RATE_STANDARD, Rates, RatesBuilder,
    RatesClient, RatesStore, RatesTable, StaticRatesClient, SystemClock, date_to_utc_midnight,
    format_atom_utc, parse_cache_json, parse_effective_from, parse_rates_response,
    parse_rates_response_with_limit, serialize_cache_json, sort_periods_descending, validate_rates_table,
};
pub use crate::validator::{
    MAX_IP_INPUT_BYTES, MAX_VAT_INPUT_BYTES, Validator, parse_vat_number, validate_country_code,
    validate_ip_address, validate_vat_number_format,
};
pub use crate::vies::{
    BoxFuture, DEFAULT_VIES_ENDPOINT, DEFAULT_VIES_MAX_RESPONSE_BYTES, DEFAULT_VIES_TIMEOUT, HttpViesClient,
    HttpViesClientBuilder, MockViesClient, MockViesReply, ViesClient, ViesResponse,
    build_check_vat_soap_envelope, is_transient_fault, parse_check_vat_soap_response,
    parse_check_vat_soap_response_with_limit, verify_vies_response_identity,
};
