//! Configuration section for `laravel-rust-vat`, read from `VAT_*` environment variables.

use std::str::FromStr;
use std::time::Duration;

use laravel::config::{Env, Section};
use laravel::time::ExactDuration;
use laravel_rust_vat_core::{
    DEFAULT_GEOLOCATION_MAX_BYTES, DEFAULT_GEOLOCATION_TIMEOUT, DEFAULT_RATES_MAX_BYTES,
    DEFAULT_RATES_TIMEOUT, DEFAULT_RATES_URL, DEFAULT_REFRESH_INTERVAL, DEFAULT_VIES_ENDPOINT,
    DEFAULT_VIES_MAX_RESPONSE_BYTES, DEFAULT_VIES_TIMEOUT, GeolocationService, HttpRatesClient,
    HttpViesClient,
};

/// Default validation failure message template for [`VatRule`](crate::VatRule).
pub const DEFAULT_VALIDATION_MESSAGE: &str = "The :attribute must be a valid EU VAT number.";

/// Default Laravel cache key used by [`CacheRatesStore`](crate::CacheRatesStore).
pub const DEFAULT_RATES_CACHE_KEY: &str = "laravel_rust_vat:rates";

/// Default stale-fallback retention TTL in Laravel's cache (7 days).
///
/// Keeping the cached entry in Laravel's cache longer than `rates_refresh_interval` (12 hours)
/// allows [`Rates`](laravel_rust_vat_core::Rates) to serve stale rates if the remote rates source
/// is temporarily unreachable.
pub const DEFAULT_RATES_STALE_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

fn read_geolocation_service(env: &Env) -> Option<GeolocationService> {
    let raw: String = env.get("VAT_GEOLOCATION_SERVICE")?;
    GeolocationService::from_str(raw.trim()).ok()
}

/// Invalid `vat` configuration setting.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
#[error("{message}")]
pub struct ConfigError {
    message: String,
}

impl ConfigError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Application settings for `laravel-rust-vat`, loaded from `VAT_*` environment variables.
///
/// ```
/// use std::time::Duration;
/// use laravel::Application;
/// use laravel_rust_vat::VatConfig;
///
/// let _builder = Application::configure().with_config(|config, _env| {
///     config.section_mut::<VatConfig>().vies_timeout = Duration::from_secs(15).into();
/// });
/// ```
#[derive(Debug, Clone, Section)]
#[non_exhaustive]
pub struct VatConfig {
    /// EC VIES SOAP 1.1 endpoint URL (`VAT_VIES_ENDPOINT`). Must use HTTPS.
    #[env("VAT_VIES_ENDPOINT", default = DEFAULT_VIES_ENDPOINT.to_owned())]
    pub vies_endpoint: String,

    /// Total VIES HTTP request timeout in seconds (`VAT_VIES_TIMEOUT`, default 10s).
    #[env("VAT_VIES_TIMEOUT", seconds, default = DEFAULT_VIES_TIMEOUT.as_secs())]
    pub vies_timeout: ExactDuration,

    /// Maximum accepted VIES SOAP response body in bytes (`VAT_VIES_MAX_RESPONSE_BYTES`, default 64 KiB).
    #[env("VAT_VIES_MAX_RESPONSE_BYTES", default = DEFAULT_VIES_MAX_RESPONSE_BYTES)]
    pub vies_max_response_bytes: usize,

    /// Remote EU VAT rates JSON URL (`VAT_RATES_URL`). Must use HTTPS.
    #[env("VAT_RATES_URL", default = DEFAULT_RATES_URL.to_owned())]
    pub rates_url: String,

    /// HTTP timeout for fetching VAT rates in seconds (`VAT_RATES_TIMEOUT`, default 10s).
    #[env("VAT_RATES_TIMEOUT", seconds, default = DEFAULT_RATES_TIMEOUT.as_secs())]
    pub rates_timeout: ExactDuration,

    /// Maximum accepted VAT rates JSON body in bytes (`VAT_RATES_MAX_BYTES`, default 2 MiB).
    #[env("VAT_RATES_MAX_BYTES", default = DEFAULT_RATES_MAX_BYTES)]
    pub rates_max_bytes: usize,

    /// Cache refresh interval in seconds (`VAT_RATES_REFRESH_INTERVAL`, default 43200s / 12h).
    #[env("VAT_RATES_REFRESH_INTERVAL", seconds, default = DEFAULT_REFRESH_INTERVAL.as_secs())]
    pub rates_refresh_interval: ExactDuration,

    /// Laravel cache store name for VAT rates (`VAT_RATES_CACHE_STORE`). Uses the default store when `None`.
    #[env("VAT_RATES_CACHE_STORE")]
    pub rates_cache_store: Option<String>,

    /// Laravel cache key for stored VAT rates (`VAT_RATES_CACHE_KEY`).
    #[env("VAT_RATES_CACHE_KEY", default = DEFAULT_RATES_CACHE_KEY.to_owned())]
    pub rates_cache_key: String,

    /// Stale-cache retention TTL in seconds (`VAT_RATES_STALE_TTL`, default 7 days).
    #[env("VAT_RATES_STALE_TTL", seconds, default = DEFAULT_RATES_STALE_TTL.as_secs())]
    pub rates_stale_ttl: ExactDuration,

    /// IP geolocation provider (`VAT_GEOLOCATION_SERVICE`: `"ip2c.org"` or `"ip2country.info"`).
    #[env(with = read_geolocation_service, default = GeolocationService::Ip2c)]
    pub geolocation_service: GeolocationService,

    /// IP geolocation HTTP timeout in seconds (`VAT_GEOLOCATION_TIMEOUT`, default 10s).
    #[env("VAT_GEOLOCATION_TIMEOUT", seconds, default = DEFAULT_GEOLOCATION_TIMEOUT.as_secs())]
    pub geolocation_timeout: ExactDuration,

    /// Maximum IP geolocation response size in bytes (`VAT_GEOLOCATION_MAX_BYTES`, default 16 KiB).
    #[env("VAT_GEOLOCATION_MAX_BYTES", default = DEFAULT_GEOLOCATION_MAX_BYTES)]
    pub geolocation_max_bytes: usize,

    /// Default validation error message template (`VAT_VALIDATION_MESSAGE`).
    #[env("VAT_VALIDATION_MESSAGE", default = DEFAULT_VALIDATION_MESSAGE.to_owned())]
    pub validation_message: String,

    /// Raw `VAT_GEOLOCATION_SERVICE` env value so invalid names are caught at boot.
    #[env("VAT_GEOLOCATION_SERVICE")]
    raw_geolocation_service: Option<String>,
}

impl VatConfig {
    /// Validates every field of `VatConfig`.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] if any URL, timeout, size cap, cache key, or geolocation service
    /// name is invalid.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(raw) = self.raw_geolocation_service.as_deref()
            && GeolocationService::from_str(raw.trim()).is_err()
        {
            return Err(ConfigError::new(format!(
                "VAT_GEOLOCATION_SERVICE must be 'ip2c.org' or 'ip2country.info', got '{raw}'"
            )));
        }

        if self.rates_cache_key.trim().is_empty() {
            return Err(ConfigError::new("rates_cache_key cannot be empty"));
        }
        if self.validation_message.trim().is_empty() {
            return Err(ConfigError::new("validation_message cannot be empty"));
        }
        if Duration::from(self.rates_stale_ttl) < Duration::from(self.rates_refresh_interval) {
            return Err(ConfigError::new(
                "rates_stale_ttl must be greater than or equal to rates_refresh_interval",
            ));
        }
        if Duration::from(self.geolocation_timeout).is_zero() {
            return Err(ConfigError::new("geolocation_timeout must be greater than zero"));
        }
        if self.geolocation_max_bytes == 0 {
            return Err(ConfigError::new(
                "geolocation_max_bytes must be greater than zero",
            ));
        }

        // Validate HTTP client builders enforce HTTPS, non-zero timeouts, and non-zero size caps.
        let _ = self.build_vies_client()?;
        let _ = self.build_rates_client()?;
        Ok(())
    }

    /// Builds an [`HttpViesClient`] from this configuration.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] when VIES settings are invalid.
    pub fn build_vies_client(&self) -> Result<HttpViesClient, ConfigError> {
        let timeout = Duration::from(self.vies_timeout);
        HttpViesClient::builder()
            .endpoint(&self.vies_endpoint)
            .timeout(timeout)
            .connect_timeout(timeout)
            .max_response_bytes(self.vies_max_response_bytes)
            .build()
            .map_err(|err| ConfigError::new(err.to_string()))
    }

    /// Builds an [`HttpRatesClient`] from this configuration.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] when rates client settings are invalid.
    pub fn build_rates_client(&self) -> Result<HttpRatesClient, ConfigError> {
        let timeout = Duration::from(self.rates_timeout);
        HttpRatesClient::builder()
            .url(&self.rates_url)
            .timeout(timeout)
            .connect_timeout(timeout)
            .max_response_bytes(self.rates_max_bytes)
            .build()
            .map_err(|err| ConfigError::new(err.to_string()))
    }
}
