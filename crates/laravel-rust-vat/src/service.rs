//! Application VAT service singleton registered by [`VatServiceProvider`](crate::VatServiceProvider).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use laravel_rust_vat_core::{
    ClientError, Countries, DEFAULT_IP2C_BASE_URL, DEFAULT_IP2COUNTRY_BASE_URL, GeolocationService,
    Geolocator, HttpIp2CountryClient, HttpIp2cClient, HttpViesClient, RATE_STANDARD, Rates, VatError,
    ViesClient, ViesError, ViesResponse, is_eu_reverse_charge, parse_vat_number, sort_periods_descending,
    validate_country_code, validate_ip_address, validate_vat_number_format,
};

use crate::cache_store::CacheRatesStore;
use crate::config::{ConfigError, VatConfig};
use crate::testing::{FakeState, VatFake};

/// Unified Laravel application service for EU VAT validation, VIES checks, cached VAT rates,
/// countries, and IP geolocation.
///
/// Registered as a singleton by [`VatServiceProvider`](crate::VatServiceProvider) and resolved
/// automatically by [`VatRule::check_existence()`](crate::VatRule::check_existence).
#[derive(Clone)]
pub struct VatService {
    inner: Arc<Inner>,
}

struct Inner {
    config: VatConfig,
    vies: HttpViesClient,
    rates: Rates,
    geolocator: Geolocator,
    fake: Mutex<Option<FakeState>>,
    next_fake_generation: AtomicU64,
}

impl std::fmt::Debug for VatService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VatService")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

impl VatService {
    /// Builds a [`VatService`] after validating `config`.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] when `config` fails validation.
    pub fn new(config: VatConfig) -> Result<Self, ConfigError> {
        config.validate()?;
        let vies = config.build_vies_client()?;
        let rates_client = config.build_rates_client()?;
        let store = CacheRatesStore::named(
            config.rates_cache_store.clone(),
            config.rates_cache_key.clone(),
            Duration::from(config.rates_stale_ttl),
        )
        .max_bytes(config.rates_max_bytes);
        let rates = Rates::builder()
            .client(rates_client)
            .store(store)
            .refresh_interval(Duration::from(config.rates_refresh_interval))
            .stale_ttl(Duration::from(config.rates_stale_ttl))
            .build();

        let geolocator = match config.geolocation_service {
            GeolocationService::Ip2c => {
                let client = HttpIp2cClient::with_options(
                    DEFAULT_IP2C_BASE_URL,
                    Duration::from(config.geolocation_timeout),
                    config.geolocation_max_bytes,
                    false,
                )
                .map_err(|err| ConfigError::new(err.to_string()))?;
                Geolocator::with_client(client)
            }
            GeolocationService::Ip2Country => {
                let client = HttpIp2CountryClient::with_options(
                    DEFAULT_IP2COUNTRY_BASE_URL,
                    Duration::from(config.geolocation_timeout),
                    config.geolocation_max_bytes,
                    false,
                )
                .map_err(|err| ConfigError::new(err.to_string()))?;
                Geolocator::with_client(client)
            }
            other => {
                return Err(ConfigError::new(format!(
                    "unsupported geolocation service: {}",
                    other.as_str()
                )));
            }
        };

        Ok(Self {
            inner: Arc::new(Inner {
                config,
                vies,
                rates,
                geolocator,
                fake: Mutex::new(None),
                next_fake_generation: AtomicU64::new(1),
            }),
        })
    }

    /// Returns the service's configuration.
    #[must_use]
    pub fn config(&self) -> &VatConfig {
        &self.inner.config
    }

    /// Returns a [`Countries`] lookup handle.
    #[must_use]
    pub const fn countries(&self) -> Countries {
        Countries::new()
    }

    /// Validates an ISO-3166-1-alpha2 country code (case-sensitive).
    #[must_use]
    pub fn validate_country_code(&self, code: &str) -> bool {
        validate_country_code(code)
    }

    /// Validates a public IPv4 or IPv6 address.
    #[must_use]
    pub fn validate_ip_address(&self, ip: &str) -> bool {
        validate_ip_address(ip)
    }

    /// Validates a VAT number's syntax without contacting VIES.
    #[must_use]
    pub fn validate_vat_number_format(&self, vat_number: &str) -> bool {
        validate_vat_number_format(vat_number)
    }

    /// Preliminary helper for EU B2B cross-border reverse-charge eligibility across the 27 EU VAT
    /// Directive member states (excluding `AX`, `GF`, `GP`, `MQ`, `RE`, `YT`, and goods-only `XI`).
    ///
    /// Not a complete tax determination: callers must still verify that the VIES-validated VAT
    /// number belongs to the buyer (including matching its prefix via
    /// [`vat_prefix_to_country_code`](laravel_rust_vat_core::vat_prefix_to_country_code)) and apply
    /// place-of-supply rules.
    #[must_use]
    pub fn is_eu_reverse_charge(
        &self,
        seller_country: &str,
        buyer_country: &str,
        has_valid_buyer_vat: bool,
    ) -> bool {
        is_eu_reverse_charge(seller_country, buyer_country, has_valid_buyer_vat)
    }

    /// Validates a VAT number's format and checks existence via VIES.
    ///
    /// Short-circuits on format failure without contacting VIES. Propagates [`ViesError`] on
    /// outages or faults (never treats an outage as valid).
    ///
    /// # Errors
    ///
    /// Returns [`ViesError`] when VIES fails or is unavailable.
    pub async fn validate_vat_number(&self, vat_number: &str) -> Result<bool, ViesError> {
        let Some((country, number)) = parse_vat_number(vat_number) else {
            return Ok(false);
        };
        self.check_vies_parts(&country, &number).await
    }

    /// Returns full VIES consultation details for a syntactically valid VAT number.
    ///
    /// Returns `Ok(None)` without contacting VIES if format validation fails.
    ///
    /// # Errors
    ///
    /// Returns [`ViesError`] when VIES fails or is unavailable.
    pub async fn vies_info(&self, vat_number: &str) -> Result<Option<ViesResponse>, ViesError> {
        let Some((country, number)) = parse_vat_number(vat_number) else {
            return Ok(None);
        };
        let info = self.get_vies_info_parts(&country, &number).await?;
        Ok(Some(info))
    }

    pub(crate) async fn check_vies_parts(
        &self,
        country_code: &str,
        vat_number: &str,
    ) -> Result<bool, ViesError> {
        self.get_vies_info_parts(country_code, vat_number)
            .await
            .map(|info| info.valid)
    }

    async fn get_vies_info_parts(
        &self,
        country_code: &str,
        vat_number: &str,
    ) -> Result<ViesResponse, ViesError> {
        let info = if let Some(outcome) = self.take_fake_vies(country_code, vat_number) {
            outcome?
        } else {
            self.inner.vies.get_info(country_code, vat_number).await?
        };
        laravel_rust_vat_core::verify_vies_response_identity(country_code, vat_number, &info)?;
        Ok(info)
    }

    /// Returns today's standard VAT rate for `country_code` (backed by Laravel's cache).
    ///
    /// # Errors
    ///
    /// Returns [`VatError`] if the country is unknown or rates cannot be loaded.
    pub async fn standard_rate_for_country(&self, country_code: &str) -> Result<f64, VatError> {
        self.rate_for_country(country_code, RATE_STANDARD).await
    }

    /// Returns today's VAT rate for `country_code` at `level` (for example `"standard"` or `"reduced"`).
    ///
    /// # Errors
    ///
    /// Returns [`VatError`] if the country/level is unknown or rates cannot be loaded.
    pub async fn rate_for_country(&self, country_code: &str, level: &str) -> Result<f64, VatError> {
        if let Some(table) = self.fake_rates_table() {
            let today = jiff::tz::Offset::UTC.to_datetime(Timestamp::now()).date();
            let midnight = laravel_rust_vat_core::date_to_utc_midnight(today)?;
            return resolve_from_table(&table, country_code, midnight, level);
        }
        self.inner.rates.get_rate_for_country(country_code, level).await
    }

    /// Returns the VAT rate for `country_code` on `datetime` at `level`.
    ///
    /// # Errors
    ///
    /// Returns [`VatError`] if the country/date/level is unknown or rates cannot be loaded.
    pub async fn rate_for_country_on_date(
        &self,
        country_code: &str,
        datetime: Timestamp,
        level: &str,
    ) -> Result<f64, VatError> {
        if let Some(table) = self.fake_rates_table() {
            return resolve_from_table(&table, country_code, datetime, level);
        }
        self.inner
            .rates
            .get_rate_for_country_on_date(country_code, datetime, level)
            .await
    }

    /// Resolves `ip_address` to an uppercase ISO-3166-1-alpha2 country code.
    ///
    /// # Errors
    ///
    /// Returns [`ClientError`] if the response violates configured size bounds.
    pub async fn locate_ip_address(&self, ip_address: &str) -> Result<Option<String>, ClientError> {
        self.inner.geolocator.locate_ip_address(ip_address).await
    }

    pub(crate) fn install_fake(&self) -> VatFake {
        let generation = self.inner.next_fake_generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.inner.fake.lock() {
            *guard = Some(FakeState::new(generation));
        }
        VatFake::new(self.clone(), generation)
    }

    pub(crate) fn with_fake_mut(&self, generation: u64, f: impl FnOnce(&mut FakeState)) {
        if let Ok(mut guard) = self.inner.fake.lock()
            && let Some(state) = guard.as_mut()
            && state.generation == generation
        {
            f(state);
        }
    }

    pub(crate) fn fake_vies_calls(&self, generation: u64) -> Vec<(String, String)> {
        self.inner
            .fake
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .filter(|s| s.generation == generation)
                    .map(|s| s.vies_calls.clone())
            })
            .unwrap_or_default()
    }

    fn take_fake_vies(
        &self,
        country_code: &str,
        vat_number: &str,
    ) -> Option<Result<ViesResponse, ViesError>> {
        let mut guard = self.inner.fake.lock().ok()?;
        let state = guard.as_mut()?;
        state
            .vies_calls
            .push((country_code.to_owned(), vat_number.to_owned()));
        let outcome = state
            .vies_queue
            .pop_front()
            .unwrap_or_else(|| state.default_vies.clone());
        Some(outcome.into_result(country_code, vat_number))
    }

    fn fake_rates_table(&self) -> Option<laravel_rust_vat_core::RatesTable> {
        let guard = self.inner.fake.lock().ok()?;
        let state = guard.as_ref()?;
        let mut table = state.rates_table.clone()?;
        sort_periods_descending(&mut table);
        Some(table)
    }
}

fn resolve_from_table(
    table: &laravel_rust_vat_core::RatesTable,
    country_code: &str,
    datetime: Timestamp,
    level: &str,
) -> Result<f64, VatError> {
    let periods = table
        .get(country_code)
        .ok_or_else(|| VatError::InvalidCountryCode(country_code.to_owned()))?;
    for period in periods {
        if datetime >= period.effective_from {
            return period.rate(level);
        }
    }
    Err(VatError::RateNotFound {
        country: country_code.to_owned(),
        date: laravel_rust_vat_core::format_atom_utc(datetime),
    })
}
