//! EU member-state VAT rates, historical periods, remote client, and cache stores.
//!
//! PHP equivalents: `Ibericode\Vat\Rates`, `Ibericode\Vat\Period`,
//! `Ibericode\Vat\Clients\Client`, `Ibericode\Vat\Clients\IbericodeVatRatesClient`,
//! and `Ibericode\Vat\Clients\ClientException`.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use url::Url;

use crate::error::sanitize_error_detail;
use crate::{BoxFuture, ClientError, VatError};

/// Standard VAT rate level key (`"standard"`).
///
/// PHP equivalent: `Rates::RATE_STANDARD`.
pub const RATE_STANDARD: &str = "standard";

/// Default upstream URL for community-maintained EU VAT rates JSON.
pub const DEFAULT_RATES_URL: &str =
    "https://raw.githubusercontent.com/ibericode/vat-rates/master/vat-rates.json";

/// Default refresh interval for cached VAT rates (12 hours = 43,200 seconds).
///
/// PHP equivalent: `Rates::__construct(..., $refreshInterval = 12 * 3600)`.
pub const DEFAULT_REFRESH_INTERVAL: Duration = Duration::from_secs(12 * 3600);

/// Default HTTP request timeout for fetching VAT rates (10 seconds).
pub const DEFAULT_RATES_TIMEOUT: Duration = Duration::from_secs(10);

/// Default maximum response/cache size in bytes (2 MiB).
pub const DEFAULT_RATES_MAX_BYTES: usize = 2 * 1024 * 1024;

/// Maximum same-origin HTTPS redirects followed when fetching VAT rates.
pub const DEFAULT_RATES_MAX_REDIRECTS: usize = 3;

/// Map of uppercase country code to its VAT rate periods.
pub type RatesTable = BTreeMap<String, Vec<Period>>;

/// One effective-date VAT rate period for a country.
///
/// PHP equivalent: `Ibericode\Vat\Period`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Period {
    /// Timestamp from which this rate schedule takes effect (inclusive).
    pub effective_from: Timestamp,
    /// Map of rate level name (e.g. `"standard"`, `"reduced"`) to percentage value (e.g. `21.0`).
    pub rates: BTreeMap<String, f64>,
}

impl Period {
    /// Creates a new rate period from an effective timestamp and rate map.
    ///
    /// PHP equivalent: `new Period($effectiveFrom, $rates)`.
    #[must_use]
    pub fn new(effective_from: Timestamp, rates: BTreeMap<String, f64>) -> Self {
        Self {
            effective_from,
            rates,
        }
    }

    /// Creates a new rate period starting at UTC midnight on `date`.
    ///
    /// # Errors
    ///
    /// Returns [`VatError::Cache`] if `date` cannot be converted to a UTC timestamp.
    pub fn from_date(date: Date, rates: BTreeMap<String, f64>) -> Result<Self, VatError> {
        let ts = date_to_utc_midnight(date)?;
        Ok(Self {
            effective_from: ts,
            rates,
        })
    }

    /// Returns the effective-from timestamp.
    ///
    /// PHP equivalent: `Period::getEffectiveFrom()`.
    #[must_use]
    pub const fn effective_from(&self) -> Timestamp {
        self.effective_from
    }

    /// Returns the VAT rate percentage for `level` (for example `"standard"` or `"reduced"`).
    ///
    /// PHP equivalent: `Period::getRate($level)`.
    ///
    /// # Errors
    ///
    /// Returns [`VatError::InvalidRateLevel`] when `level` is not present in this period.
    pub fn rate(&self, level: &str) -> Result<f64, VatError> {
        self.rates
            .get(level)
            .copied()
            .ok_or_else(|| VatError::InvalidRateLevel(level.to_owned()))
    }

    /// Returns all rate levels defined in this period.
    ///
    /// PHP equivalent: `Period::getRates()`.
    #[must_use]
    pub const fn rates(&self) -> &BTreeMap<String, f64> {
        &self.rates
    }
}

/// Converts a civil [`Date`] to UTC midnight (`00:00:00Z`) as a [`Timestamp`].
///
/// # Errors
///
/// Returns [`VatError::Cache`] if the date is outside `jiff::Timestamp` bounds.
pub fn date_to_utc_midnight(date: Date) -> Result<Timestamp, VatError> {
    jiff::tz::Offset::UTC
        .to_timestamp(date.at(0, 0, 0, 0))
        .map_err(|err| VatError::Cache(format!("invalid date: {err}")))
}

/// Parses an `effective_from` date or RFC 3339 / ATOM timestamp string into a UTC [`Timestamp`].
///
/// Accepts:
/// - RFC 3339 / ISO-8601 timestamps with offset (e.g. `"2019-01-01T00:00:00+00:00"`, `"2019-01-01T00:00:00Z"`)
/// - `YYYY-MM-DD` (interpreted at UTC midnight)
/// - `YYYY/MM/DD` (matching PHP's `DateTimeImmutable('2000/01/01')`, interpreted at UTC midnight)
///
/// # Errors
///
/// Returns [`ClientError::MalformedResponse`] if the string is not a valid date or timestamp.
pub fn parse_effective_from(raw: &str) -> Result<Timestamp, ClientError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ClientError::MalformedResponse(
            "effective_from cannot be empty".to_owned(),
        ));
    }

    if let Ok(ts) = Timestamp::from_str(trimmed) {
        return Ok(ts);
    }

    let normalized = if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'/') {
        trimmed.replace('/', "-")
    } else {
        trimmed.to_owned()
    };

    if let Ok(date) = Date::from_str(&normalized) {
        return date_to_utc_midnight(date)
            .map_err(|err| ClientError::MalformedResponse(sanitize_error_detail(&err.to_string())));
    }

    Err(ClientError::MalformedResponse(format!(
        "invalid effective_from timestamp: {}",
        sanitize_error_detail(trimmed)
    )))
}

/// Formats a [`Timestamp`] in RFC 3339 / PHP `DATE_ATOM` form (`YYYY-MM-DDTHH:MM:SS+00:00`).
#[must_use]
pub fn format_atom_utc(ts: Timestamp) -> String {
    let dt = jiff::tz::Offset::UTC.to_datetime(ts);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+00:00",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// Sorts each country's periods descending by `effective_from` (newest first), stably.
pub fn sort_periods_descending(table: &mut RatesTable) {
    for periods in table.values_mut() {
        periods.sort_by_key(|a| std::cmp::Reverse(a.effective_from));
    }
}

/// Validates semantic invariants on a deserialized [`RatesTable`].
///
/// Ensures country keys are `1..=8` ASCII characters, rate level keys are non-empty ASCII, and
/// every rate percentage is finite and within `0.0..=100.0`.
///
/// # Errors
///
/// Returns [`ClientError::MalformedResponse`] if any entry violates these invariants.
pub fn validate_rates_table(table: &RatesTable) -> Result<(), ClientError> {
    if table.is_empty() {
        return Err(ClientError::MalformedResponse(
            "VAT rates table cannot be empty".to_owned(),
        ));
    }
    for (country, periods) in table {
        if country.is_empty() || country.len() > 8 || !country.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(ClientError::MalformedResponse(format!(
                "invalid country key {}",
                sanitize_error_detail(country)
            )));
        }
        for period in periods {
            for (level, rate) in &period.rates {
                if level.is_empty() || level.len() > 64 || !level.is_ascii() {
                    return Err(ClientError::MalformedResponse(format!(
                        "invalid rate level for country {}",
                        sanitize_error_detail(country)
                    )));
                }
                if !rate.is_finite() || !(0.0..=100.0).contains(rate) {
                    return Err(ClientError::MalformedResponse(format!(
                        "out-of-range rate for country {}",
                        sanitize_error_detail(country)
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Parses an upstream `vat-rates.json` HTTP response body (`{"items": { ... }}`).
///
/// Enforces size limits and validates that every rate is a finite number in `0.0..=100.0`.
///
/// PHP equivalent: `IbericodeVatRatesClient::parseResponse()`.
///
/// # Errors
///
/// Returns [`ClientError::ResponseTooLarge`] or [`ClientError::MalformedResponse`].
pub fn parse_rates_response(body: &[u8]) -> Result<RatesTable, ClientError> {
    parse_rates_response_with_limit(body, DEFAULT_RATES_MAX_BYTES)
}

/// Parses an upstream `vat-rates.json` body with a custom maximum byte cap.
///
/// # Errors
///
/// Returns [`ClientError::ResponseTooLarge`] or [`ClientError::MalformedResponse`].
pub fn parse_rates_response_with_limit(body: &[u8], max_bytes: usize) -> Result<RatesTable, ClientError> {
    if body.len() > max_bytes {
        return Err(ClientError::ResponseTooLarge { limit: max_bytes });
    }
    if body.is_empty() {
        return Err(ClientError::MalformedResponse(
            "empty VAT rates response".to_owned(),
        ));
    }

    let root: serde_json::Value = serde_json::from_slice(body)
        .map_err(|_| ClientError::MalformedResponse("invalid JSON response".to_owned()))?;

    let items = root
        .as_object()
        .and_then(|obj| obj.get("items"))
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| {
            ClientError::MalformedResponse("Malformed response from VAT rates service.".to_owned())
        })?;

    let table = parse_country_map(items)?;
    validate_rates_table(&table)?;
    Ok(table)
}

fn parse_country_map(items: &serde_json::Map<String, serde_json::Value>) -> Result<RatesTable, ClientError> {
    let mut table = RatesTable::new();
    for (country, periods_val) in items {
        if country.is_empty() || country.len() > 8 || !country.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(ClientError::MalformedResponse(format!(
                "invalid country key {}",
                sanitize_error_detail(country)
            )));
        }
        let Some(periods_arr) = periods_val.as_array() else {
            return Err(ClientError::MalformedResponse(format!(
                "Malformed periods for country {}.",
                sanitize_error_detail(country)
            )));
        };

        let mut periods = Vec::with_capacity(periods_arr.len());
        for period_val in periods_arr {
            let Some(period_obj) = period_val.as_object() else {
                return Err(ClientError::MalformedResponse(format!(
                    "Malformed period entry for country {}.",
                    sanitize_error_detail(country)
                )));
            };
            let Some(effective_raw) = period_obj
                .get("effective_from")
                .and_then(serde_json::Value::as_str)
            else {
                return Err(ClientError::MalformedResponse(format!(
                    "Malformed period entry for country {}.",
                    sanitize_error_detail(country)
                )));
            };
            let Some(rates_obj) = period_obj.get("rates").and_then(serde_json::Value::as_object) else {
                return Err(ClientError::MalformedResponse(format!(
                    "Malformed period entry for country {}.",
                    sanitize_error_detail(country)
                )));
            };

            let effective_from = parse_effective_from(effective_raw)?;
            let mut rates_map = BTreeMap::new();
            for (level, rate_val) in rates_obj {
                if level.is_empty() || level.len() > 64 || !level.is_ascii() {
                    return Err(ClientError::MalformedResponse(format!(
                        "invalid rate level for country {}",
                        sanitize_error_detail(country)
                    )));
                }
                let Some(rate) = rate_val.as_f64() else {
                    return Err(ClientError::MalformedResponse(format!(
                        "non-numeric rate for country {}",
                        sanitize_error_detail(country)
                    )));
                };
                if !rate.is_finite() || !(0.0..=100.0).contains(&rate) {
                    return Err(ClientError::MalformedResponse(format!(
                        "out-of-range rate for country {}",
                        sanitize_error_detail(country)
                    )));
                }
                rates_map.insert(level.clone(), rate);
            }
            periods.push(Period::new(effective_from, rates_map));
        }

        table.insert(country.clone(), periods);
    }

    Ok(table)
}

/// Parses the local JSON cache format written by [`FileRatesStore`] and PHP `Rates`.
///
/// Returns `None` if the bytes are empty, oversized, corrupt, or fail semantic validation
/// (matching PHP's "unreadable cache is treated as missing" rule).
#[must_use]
pub fn parse_cache_json(body: &[u8]) -> Option<RatesTable> {
    if body.is_empty() || body.len() > DEFAULT_RATES_MAX_BYTES {
        return None;
    }
    let root: serde_json::Value = serde_json::from_slice(body).ok()?;
    let map = root.as_object()?;
    let mut table = parse_country_map(map).ok()?;
    validate_rates_table(&table).ok()?;
    sort_periods_descending(&mut table);
    Some(table)
}

/// Serializes a [`RatesTable`] into the PHP-compatible JSON cache format.
///
/// # Errors
///
/// Returns [`VatError::Cache`] if JSON serialization fails.
pub fn serialize_cache_json(table: &RatesTable) -> Result<String, VatError> {
    #[derive(Serialize)]
    struct WirePeriod<'a> {
        effective_from: String,
        rates: &'a BTreeMap<String, f64>,
    }

    let mut out: BTreeMap<&str, Vec<WirePeriod<'_>>> = BTreeMap::new();
    for (country, periods) in table {
        let items = periods
            .iter()
            .map(|p| WirePeriod {
                effective_from: format_atom_utc(p.effective_from),
                rates: &p.rates,
            })
            .collect();
        out.insert(country.as_str(), items);
    }

    serde_json::to_string(&out).map_err(|err| VatError::Cache(err.to_string()))
}

/// Async remote VAT rates client interface.
///
/// PHP equivalent: `Ibericode\Vat\Clients\Client`.
pub trait RatesClient: Send + Sync {
    /// Fetches VAT rates grouped by country code.
    ///
    /// PHP equivalent: `Client::fetch()`.
    fn fetch(&self) -> BoxFuture<'_, Result<RatesTable, ClientError>>;
}

impl<T: RatesClient + ?Sized> RatesClient for Arc<T> {
    fn fetch(&self) -> BoxFuture<'_, Result<RatesTable, ClientError>> {
        (**self).fetch()
    }
}

/// Builder for [`HttpRatesClient`].
#[derive(Debug, Clone)]
pub struct HttpRatesClientBuilder {
    url: String,
    timeout: Duration,
    connect_timeout: Duration,
    max_response_bytes: usize,
    max_redirects: usize,
    allow_insecure_http: bool,
}

impl Default for HttpRatesClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpRatesClientBuilder {
    /// Creates a builder pointing at [`DEFAULT_RATES_URL`] with 10s timeout and 2 MiB size cap.
    #[must_use]
    pub fn new() -> Self {
        Self {
            url: DEFAULT_RATES_URL.to_owned(),
            timeout: DEFAULT_RATES_TIMEOUT,
            connect_timeout: DEFAULT_RATES_TIMEOUT,
            max_response_bytes: DEFAULT_RATES_MAX_BYTES,
            max_redirects: DEFAULT_RATES_MAX_REDIRECTS,
            allow_insecure_http: false,
        }
    }

    /// Overrides the remote VAT rates JSON URL.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = url.into();
        self
    }

    /// Sets the total HTTP request timeout (default 10 seconds).
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets the TCP/TLS connect timeout (default 10 seconds).
    #[must_use]
    pub const fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Sets the maximum accepted response body size in bytes (default 2 MiB).
    #[must_use]
    pub const fn max_response_bytes(mut self, limit: usize) -> Self {
        self.max_response_bytes = limit;
        self
    }

    /// Sets the maximum number of same-origin redirects to follow (default 3).
    #[must_use]
    pub const fn max_redirects(mut self, max_redirects: usize) -> Self {
        self.max_redirects = max_redirects;
        self
    }

    /// Allows plain `http://` URLs (for local mock servers in tests).
    #[must_use]
    pub const fn allow_insecure_http(mut self, allow: bool) -> Self {
        self.allow_insecure_http = allow;
        self
    }

    /// Validates configuration and constructs an [`HttpRatesClient`].
    ///
    /// # Errors
    ///
    /// Returns [`ClientError::InvalidConfig`] on invalid URL, non-HTTPS URL without opt-in,
    /// zero timeout, or zero byte limit.
    pub fn build(self) -> Result<HttpRatesClient, ClientError> {
        if self.timeout.is_zero() || self.connect_timeout.is_zero() {
            return Err(ClientError::InvalidConfig(
                "rates timeout must be greater than zero".to_owned(),
            ));
        }
        if self.max_response_bytes == 0 {
            return Err(ClientError::InvalidConfig(
                "rates max_response_bytes must be greater than zero".to_owned(),
            ));
        }

        let parsed = Url::parse(&self.url)
            .map_err(|err| ClientError::InvalidConfig(format!("invalid rates URL: {err}")))?;
        match parsed.scheme() {
            "https" => {}
            "http" if self.allow_insecure_http => {}
            other => {
                return Err(ClientError::InvalidConfig(format!(
                    "rates URL must use https (got {other})"
                )));
            }
        }

        let max_redirects = self.max_redirects;
        let allow_http = self.allow_insecure_http;
        let expected_origin = parsed.origin();
        let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > max_redirects {
                return attempt.error("too many redirects");
            }
            if !allow_http && attempt.url().scheme() != "https" {
                return attempt.error("redirect to non-https URL rejected");
            }
            if attempt.url().origin() != expected_origin {
                return attempt.error("cross-origin redirect rejected");
            }
            attempt.follow()
        });

        let http = reqwest::Client::builder()
            .redirect(redirect_policy)
            .connect_timeout(self.connect_timeout)
            .timeout(self.timeout)
            .build()
            .map_err(|err| ClientError::InvalidConfig(format!("failed to build HTTP client: {err}")))?;

        Ok(HttpRatesClient {
            http,
            url: parsed,
            max_response_bytes: self.max_response_bytes,
        })
    }
}

/// HTTPS client that fetches EU VAT rates from `ibericode/vat-rates`.
///
/// PHP equivalent: `Ibericode\Vat\Clients\IbericodeVatRatesClient`.
#[derive(Debug, Clone)]
pub struct HttpRatesClient {
    http: reqwest::Client,
    url: Url,
    max_response_bytes: usize,
}

impl HttpRatesClient {
    /// Returns a builder for configuring [`HttpRatesClient`].
    #[must_use]
    pub fn builder() -> HttpRatesClientBuilder {
        HttpRatesClientBuilder::new()
    }

    /// Returns the configured remote URL.
    #[must_use]
    pub fn url(&self) -> &str {
        self.url.as_str()
    }
}

impl RatesClient for HttpRatesClient {
    fn fetch(&self) -> BoxFuture<'_, Result<RatesTable, ClientError>> {
        Box::pin(async move {
            let response = self.http.get(self.url.clone()).send().await.map_err(|err| {
                if err.is_timeout() {
                    ClientError::Timeout
                } else {
                    ClientError::Http {
                        status: err.status().map(|s| s.as_u16()),
                        message: "error fetching VAT rates".to_owned(),
                    }
                }
            })?;

            let status = response.status();
            if !status.is_success() {
                return Err(ClientError::Http {
                    status: Some(status.as_u16()),
                    message: format!("VAT rates service returned HTTP {}", status.as_u16()),
                });
            }

            let body = read_bounded_client_body(response, self.max_response_bytes).await?;
            parse_rates_response_with_limit(&body, self.max_response_bytes)
        })
    }
}

pub(crate) async fn read_bounded_client_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ClientError> {
    if let Some(len) = response.content_length()
        && len > limit as u64
    {
        return Err(ClientError::ResponseTooLarge { limit });
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        if err.is_timeout() {
            ClientError::Timeout
        } else {
            ClientError::Http {
                status: None,
                message: "error reading HTTP response body".to_owned(),
            }
        }
    })? {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(ClientError::ResponseTooLarge { limit });
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Deterministic in-memory [`RatesClient`] for tests and offline use.
#[derive(Debug, Clone)]
pub struct StaticRatesClient {
    outcome: Arc<StdMutex<Result<RatesTable, String>>>,
    calls: Arc<AtomicU64>,
}

impl StaticRatesClient {
    /// Creates a client that returns a clone of `table` on each fetch.
    #[must_use]
    pub fn with_table(table: RatesTable) -> Self {
        Self {
            outcome: Arc::new(StdMutex::new(Ok(table))),
            calls: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Creates a client that fails every fetch with [`ClientError::Http`].
    #[must_use]
    pub fn failing(message: impl Into<String>) -> Self {
        Self {
            outcome: Arc::new(StdMutex::new(Err(message.into()))),
            calls: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Switches this client's outcome dynamically (useful for testing outage recovery).
    pub fn set_table(&self, table: RatesTable) {
        if let Ok(mut guard) = self.outcome.lock() {
            *guard = Ok(table);
        }
    }

    /// Switches this client to fail with `message`.
    pub fn set_failing(&self, message: impl Into<String>) {
        if let Ok(mut guard) = self.outcome.lock() {
            *guard = Err(message.into());
        }
    }

    /// Returns how many times `fetch()` has been called.
    #[must_use]
    pub fn call_count(&self) -> u64 {
        self.calls.load(Ordering::SeqCst)
    }
}

impl RatesClient for StaticRatesClient {
    fn fetch(&self) -> BoxFuture<'_, Result<RatesTable, ClientError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let guard = self
                .outcome
                .lock()
                .map_err(|_| ClientError::MalformedResponse("static client lock poisoned".to_owned()))?;
            match &*guard {
                Ok(table) => Ok(table.clone()),
                Err(msg) => Err(ClientError::Http {
                    status: None,
                    message: sanitize_error_detail(msg),
                }),
            }
        })
    }
}

/// Cached VAT rates paired with the timestamp when they were stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CachedRates {
    /// Cached country rate schedules.
    pub table: RatesTable,
    /// UTC timestamp when the rates were persisted.
    pub fetched_at: Timestamp,
}

impl CachedRates {
    /// Creates a new [`CachedRates`] entry.
    #[must_use]
    pub fn new(table: RatesTable, fetched_at: Timestamp) -> Self {
        Self { table, fetched_at }
    }
}

/// Persistence backend for cached VAT rates.
///
/// Implemented by [`NoopRatesStore`], [`MemoryRatesStore`], [`FileRatesStore`], and by the
/// Laravel cache-backed store in `laravel-rust-vat`.
pub trait RatesStore: Send + Sync {
    /// Loads cached rates if present and readable. Corrupt or missing entries return `Ok(None)`.
    fn load(&self) -> BoxFuture<'_, Result<Option<CachedRates>, VatError>>;

    /// Persists fresh rates along with `fetched_at`.
    fn save<'a>(
        &'a self,
        table: &'a RatesTable,
        fetched_at: Timestamp,
    ) -> BoxFuture<'a, Result<(), VatError>>;
}

impl<T: RatesStore + ?Sized> RatesStore for Arc<T> {
    fn load(&self) -> BoxFuture<'_, Result<Option<CachedRates>, VatError>> {
        (**self).load()
    }

    fn save<'a>(
        &'a self,
        table: &'a RatesTable,
        fetched_at: Timestamp,
    ) -> BoxFuture<'a, Result<(), VatError>> {
        (**self).save(table, fetched_at)
    }
}

/// Store that never reads or writes a persistent cache (equivalent to PHP `storagePath = ""`).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopRatesStore;

impl RatesStore for NoopRatesStore {
    fn load(&self) -> BoxFuture<'_, Result<Option<CachedRates>, VatError>> {
        Box::pin(async { Ok(None) })
    }

    fn save<'a>(
        &'a self,
        _table: &'a RatesTable,
        _fetched_at: Timestamp,
    ) -> BoxFuture<'a, Result<(), VatError>> {
        Box::pin(async { Ok(()) })
    }
}

/// In-memory [`RatesStore`] safe to share across clones.
#[derive(Debug, Clone, Default)]
pub struct MemoryRatesStore {
    entry: Arc<StdMutex<Option<CachedRates>>>,
}

impl MemoryRatesStore {
    /// Creates an empty in-memory store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl RatesStore for MemoryRatesStore {
    fn load(&self) -> BoxFuture<'_, Result<Option<CachedRates>, VatError>> {
        Box::pin(async move {
            let guard = self
                .entry
                .lock()
                .map_err(|_| VatError::Cache("memory rates store lock poisoned".to_owned()))?;
            Ok(guard.clone())
        })
    }

    fn save<'a>(
        &'a self,
        table: &'a RatesTable,
        fetched_at: Timestamp,
    ) -> BoxFuture<'a, Result<(), VatError>> {
        let entry = CachedRates::new(table.clone(), fetched_at);
        Box::pin(async move {
            let mut guard = self
                .entry
                .lock()
                .map_err(|_| VatError::Cache("memory rates store lock poisoned".to_owned()))?;
            *guard = Some(entry);
            Ok(())
        })
    }
}

/// File-backed JSON [`RatesStore`] matching PHP `Rates`'s atomic file cache.
///
/// Store cache files inside a private, application-owned directory (never a world-writable
/// directory such as `/tmp`). Reads refuse symlinks, verify the opened handle's file type and
/// modification timestamp, bound reads to [`DEFAULT_RATES_MAX_BYTES`], and treat corrupt files as
/// missing. Writes create a `0600` temporary file exclusively (`create_new`) in the same directory
/// and atomically rename it into place.
#[derive(Debug, Clone)]
pub struct FileRatesStore {
    path: PathBuf,
    max_bytes: usize,
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

impl FileRatesStore {
    /// Creates a file store pointing at `path` inside a private application-owned directory.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            max_bytes: DEFAULT_RATES_MAX_BYTES,
        }
    }

    /// Returns the configured cache file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn load_sync(&self) -> Option<CachedRates> {
        let link_meta = fs::symlink_metadata(&self.path).ok()?;
        if link_meta.file_type().is_symlink() || !link_meta.is_file() {
            return None;
        }

        let file = File::open(&self.path).ok()?;
        let handle_meta = file.metadata().ok()?;
        if !handle_meta.is_file() {
            return None;
        }
        let modified = handle_meta.modified().ok()?;
        let fetched_at = system_time_to_timestamp(modified)?;

        let mut buf = Vec::new();
        let limit = (self.max_bytes as u64).saturating_add(1);
        file.take(limit).read_to_end(&mut buf).ok()?;
        if buf.len() > self.max_bytes {
            return None;
        }
        let table = parse_cache_json(&buf)?;
        Some(CachedRates::new(table, fetched_at))
    }

    fn save_sync(&self, table: &RatesTable) -> Result<(), VatError> {
        let payload = serialize_cache_json(table)?;
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| VatError::Cache("invalid rates cache file path".to_owned()))?;

        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);

        let mut created: Option<(PathBuf, File)> = None;
        for _ in 0..16 {
            let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let tmp_path = parent.join(format!("{file_name}.{pid}.{nanos}.{seq}.tmp"));
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            opts.mode(0o600);
            match opts.open(&tmp_path) {
                Ok(file) => {
                    created = Some((tmp_path, file));
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(VatError::Cache(format!(
                        "failed to create temp cache file: {err}"
                    )));
                }
            }
        }

        let (tmp_path, mut file) = created
            .ok_or_else(|| VatError::Cache("failed to allocate unique temp cache filename".to_owned()))?;

        if let Err(err) = file.write_all(payload.as_bytes()).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&tmp_path);
            return Err(VatError::Cache(format!("failed to write temp cache file: {err}")));
        }
        drop(file);

        if let Err(err) = fs::rename(&tmp_path, &self.path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(VatError::Cache(format!(
                "failed to atomically replace cache file: {err}"
            )));
        }
        Ok(())
    }
}

fn system_time_to_timestamp(time: SystemTime) -> Option<Timestamp> {
    let dur = time.duration_since(UNIX_EPOCH).ok()?;
    let secs = i64::try_from(dur.as_secs()).ok()?;
    let nanos = i32::try_from(dur.subsec_nanos()).ok()?;
    Timestamp::new(secs, nanos).ok()
}

impl RatesStore for FileRatesStore {
    fn load(&self) -> BoxFuture<'_, Result<Option<CachedRates>, VatError>> {
        Box::pin(async move { Ok(self.load_sync()) })
    }

    fn save<'a>(
        &'a self,
        table: &'a RatesTable,
        _fetched_at: Timestamp,
    ) -> BoxFuture<'a, Result<(), VatError>> {
        Box::pin(async move { self.save_sync(table) })
    }
}

/// Clock source for deterministic testing of rate dates and cache refresh intervals.
pub trait Clock: Send + Sync {
    /// Returns the current UTC [`Timestamp`].
    fn now(&self) -> Timestamp;
}

/// Real wall-clock implementation using `jiff::Timestamp::now()`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Fixed clock for deterministic tests.
#[derive(Debug, Clone, Copy)]
pub struct FixedClock(pub Timestamp);

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        self.0
    }
}

struct MemoryCache {
    table: RatesTable,
    fetched_at: Timestamp,
    stale: bool,
    last_attempt_at: Timestamp,
}

/// Resolves EU member-state VAT rates by country, date, and rate level, with caching and
/// bounded stale-cache fallback on remote outages.
///
/// PHP equivalent: `Ibericode\Vat\Rates`.
///
/// ```
/// use std::collections::BTreeMap;
/// use jiff::civil::date;
/// use laravel_rust_vat_core::{
///     Period, RATE_STANDARD, Rates, RatesTable, StaticRatesClient, date_to_utc_midnight,
/// };
///
/// # async fn example() -> Result<(), laravel_rust_vat_core::VatError> {
/// let mut table = RatesTable::new();
/// table.insert(
///     "NL".to_owned(),
///     vec![Period::from_date(
///         date(2019, 1, 1),
///         BTreeMap::from([("standard".to_owned(), 21.0), ("reduced".to_owned(), 9.0)]),
///     )?],
/// );
/// let rates = Rates::builder()
///     .client(StaticRatesClient::with_table(table))
///     .build();
/// let rate = rates
///     .get_rate_for_country_on_date("NL", date_to_utc_midnight(date(2025, 1, 1))?, RATE_STANDARD)
///     .await?;
/// assert_eq!(rate, 21.0);
/// # Ok(())
/// # }
/// ```
pub struct Rates {
    client: Arc<dyn RatesClient>,
    store: Arc<dyn RatesStore>,
    clock: Arc<dyn Clock>,
    refresh_interval: Duration,
    stale_ttl: Option<Duration>,
    memory: Mutex<Option<MemoryCache>>,
}

impl std::fmt::Debug for Rates {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rates")
            .field("refresh_interval", &self.refresh_interval)
            .field("stale_ttl", &self.stale_ttl)
            .finish_non_exhaustive()
    }
}

/// Builder for [`Rates`].
pub struct RatesBuilder {
    client: Option<Arc<dyn RatesClient>>,
    store: Arc<dyn RatesStore>,
    clock: Arc<dyn Clock>,
    refresh_interval: Duration,
    stale_ttl: Option<Duration>,
}

impl Default for RatesBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl RatesBuilder {
    /// Creates a builder with [`NoopRatesStore`], [`SystemClock`], and 12-hour refresh interval.
    #[must_use]
    pub fn new() -> Self {
        Self {
            client: None,
            store: Arc::new(NoopRatesStore),
            clock: Arc::new(SystemClock),
            refresh_interval: DEFAULT_REFRESH_INTERVAL,
            stale_ttl: None,
        }
    }

    /// Sets the remote [`RatesClient`].
    #[must_use]
    pub fn client(mut self, client: impl RatesClient + 'static) -> Self {
        self.client = Some(Arc::new(client));
        self
    }

    /// Sets a shared [`RatesClient`] trait object.
    #[must_use]
    pub fn client_arc(mut self, client: Arc<dyn RatesClient>) -> Self {
        self.client = Some(client);
        self
    }

    /// Sets the [`RatesStore`] persistence backend.
    #[must_use]
    pub fn store(mut self, store: impl RatesStore + 'static) -> Self {
        self.store = Arc::new(store);
        self
    }

    /// Sets a shared [`RatesStore`] trait object.
    #[must_use]
    pub fn store_arc(mut self, store: Arc<dyn RatesStore>) -> Self {
        self.store = store;
        self
    }

    /// Configures a file-backed JSON cache at `path`.
    #[must_use]
    pub fn file_cache(mut self, path: impl Into<PathBuf>) -> Self {
        self.store = Arc::new(FileRatesStore::new(path));
        self
    }

    /// Sets how long cached rates remain fresh before triggering a remote refresh.
    ///
    /// Defaults to 12 hours ([`DEFAULT_REFRESH_INTERVAL`]). Setting `Duration::ZERO` always
    /// attempts a refresh while still falling back to a readable stale cache on remote error.
    #[must_use]
    pub const fn refresh_interval(mut self, interval: Duration) -> Self {
        self.refresh_interval = interval;
        self
    }

    /// Sets the maximum age allowed when serving stale fallback rates during a remote outage.
    ///
    /// When `None` (default, matching PHP `Rates`), any readable cached entry may be served as
    /// stale fallback while retrying on subsequent refresh windows.
    #[must_use]
    pub const fn stale_ttl(mut self, stale_ttl: Duration) -> Self {
        self.stale_ttl = Some(stale_ttl);
        self
    }

    /// Sets a custom [`Clock`] (useful for deterministic testing).
    #[must_use]
    pub fn clock(mut self, clock: impl Clock + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Builds [`Rates`] using the provided client, or falls back to a default [`HttpRatesClient`]
    /// if none was configured.
    #[must_use]
    pub fn build(self) -> Rates {
        let client = self
            .client
            .unwrap_or_else(|| match HttpRatesClient::builder().build() {
                Ok(http) => Arc::new(http),
                Err(err) => Arc::new(StaticRatesClient::failing(err.to_string())),
            });
        Rates {
            client,
            store: self.store,
            clock: self.clock,
            refresh_interval: self.refresh_interval,
            stale_ttl: self.stale_ttl,
            memory: Mutex::new(None),
        }
    }

    /// Builds [`Rates`], returning an error if the default [`HttpRatesClient`] fails to construct.
    ///
    /// # Errors
    ///
    /// Returns [`ClientError`] if no client was supplied and building [`HttpRatesClient`] fails.
    pub fn try_build(self) -> Result<Rates, ClientError> {
        let client: Arc<dyn RatesClient> = match self.client {
            Some(c) => c,
            None => Arc::new(HttpRatesClient::builder().build()?),
        };
        Ok(Rates {
            client,
            store: self.store,
            clock: self.clock,
            refresh_interval: self.refresh_interval,
            stale_ttl: self.stale_ttl,
            memory: Mutex::new(None),
        })
    }
}

impl Rates {
    /// Returns a [`RatesBuilder`].
    #[must_use]
    pub fn builder() -> RatesBuilder {
        RatesBuilder::new()
    }

    /// Returns the configured cache refresh interval.
    #[must_use]
    pub const fn refresh_interval(&self) -> Duration {
        self.refresh_interval
    }

    /// Returns the VAT rate for `country_code` at `level` as of today (UTC midnight).
    ///
    /// PHP equivalent: `Rates::getRateForCountry($countryCode, $level = 'standard')` (note: PHP
    /// uses the local default timezone's midnight; Rust always uses UTC midnight).
    ///
    /// # Errors
    ///
    /// Returns [`VatError::InvalidCountryCode`], [`VatError::RateNotFound`],
    /// [`VatError::InvalidRateLevel`], or [`VatError::Client`].
    pub async fn get_rate_for_country(&self, country_code: &str, level: &str) -> Result<f64, VatError> {
        let today = jiff::tz::Offset::UTC.to_datetime(self.clock.now()).date();
        let midnight = date_to_utc_midnight(today)?;
        self.get_rate_for_country_on_date(country_code, midnight, level)
            .await
    }

    /// Returns the standard VAT rate (`"standard"`) for `country_code` as of today (UTC midnight).
    ///
    /// PHP equivalent: `Rates::getRateForCountry($countryCode)`.
    ///
    /// # Errors
    ///
    /// Same as [`Self::get_rate_for_country`].
    pub async fn get_standard_rate_for_country(&self, country_code: &str) -> Result<f64, VatError> {
        self.get_rate_for_country(country_code, RATE_STANDARD).await
    }

    /// Returns the VAT rate for `country_code` on `datetime` at `level`.
    ///
    /// PHP equivalent: `Rates::getRateForCountryOnDate($countryCode, $datetime, $level = 'standard')`.
    ///
    /// # Errors
    ///
    /// Returns [`VatError::InvalidCountryCode`], [`VatError::RateNotFound`],
    /// [`VatError::InvalidRateLevel`], or [`VatError::Client`].
    pub async fn get_rate_for_country_on_date(
        &self,
        country_code: &str,
        datetime: Timestamp,
        level: &str,
    ) -> Result<f64, VatError> {
        let mut guard = self.memory.lock().await;
        let now = self.clock.now();

        let needs_reload = match guard.as_ref() {
            None => true,
            Some(entry) if entry.stale => {
                // Never serve a stale entry past stale_ttl even if a recent refresh failed.
                !is_within_stale_horizon(entry.fetched_at, now, self.stale_ttl)
                    || self.refresh_interval.is_zero()
                    || !is_cache_fresh(entry.last_attempt_at, now, self.refresh_interval)
            }
            Some(entry) => !is_cache_fresh(entry.fetched_at, now, self.refresh_interval),
        };

        if needs_reload {
            let mem_fallback = guard
                .as_ref()
                .filter(|entry| is_within_stale_horizon(entry.fetched_at, now, self.stale_ttl))
                .map(|entry| CachedRates::new(entry.table.clone(), entry.fetched_at));
            let loaded = self.load_or_refresh(now, mem_fallback).await?;
            *guard = Some(loaded);
        }

        let entry = guard
            .as_ref()
            .ok_or_else(|| VatError::Cache("rates table unexpectedly empty".to_owned()))?;

        let periods = entry
            .table
            .get(country_code)
            .ok_or_else(|| VatError::InvalidCountryCode(country_code.to_owned()))?;

        for period in periods {
            if datetime >= period.effective_from {
                return period.rate(level);
            }
        }

        Err(VatError::RateNotFound {
            country: country_code.to_owned(),
            date: format_atom_utc(datetime),
        })
    }

    /// Forces a reload from the remote client, updating both memory and persistent store.
    ///
    /// # Errors
    ///
    /// Returns [`VatError::Client`] if the remote fetch fails or returns invalid data.
    pub async fn refresh(&self) -> Result<(), VatError> {
        let mut fresh = self.client.fetch().await?;
        validate_rates_table(&fresh)?;
        sort_periods_descending(&mut fresh);
        let now = self.clock.now();
        if let Err(err) = self.store.save(&fresh, now).await {
            tracing::warn!(error = %err, "vat: failed to persist refreshed rates to store");
        }
        let mut guard = self.memory.lock().await;
        *guard = Some(MemoryCache {
            table: fresh,
            fetched_at: now,
            stale: false,
            last_attempt_at: now,
        });
        Ok(())
    }

    async fn load_or_refresh(
        &self,
        now: Timestamp,
        mut stale_fallback: Option<CachedRates>,
    ) -> Result<MemoryCache, VatError> {
        match self.store.load().await {
            Ok(Some(mut cached)) => match validate_rates_table(&cached.table) {
                Ok(()) => {
                    sort_periods_descending(&mut cached.table);
                    if is_cache_fresh(cached.fetched_at, now, self.refresh_interval) {
                        return Ok(MemoryCache {
                            table: cached.table,
                            fetched_at: cached.fetched_at,
                            stale: false,
                            last_attempt_at: now,
                        });
                    }
                    if is_within_stale_horizon(cached.fetched_at, now, self.stale_ttl) {
                        stale_fallback = Some(cached);
                    }
                }
                Err(_) => {
                    tracing::warn!("vat: cached rates failed semantic validation; treating as miss");
                }
            },
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "vat: cache store load failed; treating as cache miss");
            }
        }

        match self.client.fetch().await {
            Ok(mut fresh) => {
                validate_rates_table(&fresh)?;
                sort_periods_descending(&mut fresh);
                if let Err(err) = self.store.save(&fresh, now).await {
                    tracing::warn!(error = %err, "vat: failed to save fetched rates to store");
                }
                Ok(MemoryCache {
                    table: fresh,
                    fetched_at: now,
                    stale: false,
                    last_attempt_at: now,
                })
            }
            Err(err) => {
                let post_fetch_now = self.clock.now();
                if let Some(mut stale) = stale_fallback
                    && is_within_stale_horizon(stale.fetched_at, post_fetch_now, self.stale_ttl)
                {
                    sort_periods_descending(&mut stale.table);
                    tracing::warn!("vat: remote rates fetch failed; serving stale cached rates");
                    Ok(MemoryCache {
                        table: stale.table,
                        fetched_at: stale.fetched_at,
                        stale: true,
                        last_attempt_at: post_fetch_now,
                    })
                } else {
                    Err(VatError::Client(err))
                }
            }
        }
    }
}

/// Maximum tolerated clock skew (in seconds) when a cached `fetched_at` is slightly ahead of `now`.
/// Larger future timestamps are treated as untrusted so they cannot suppress refreshes or stale expiry.
const MAX_FUTURE_CLOCK_SKEW_SECS: i64 = 5;

fn is_cache_fresh(fetched_at: Timestamp, now: Timestamp, refresh_interval: Duration) -> bool {
    if refresh_interval.is_zero() {
        return false;
    }
    if now.as_second().saturating_sub(fetched_at.as_second()) < -MAX_FUTURE_CLOCK_SKEW_SECS {
        return false;
    }
    let Ok(elapsed) = now.duration_since(fetched_at).try_into() else {
        // Within the small tolerated clock-skew window (<= 5s ahead of now).
        return true;
    };
    let elapsed: Duration = elapsed;
    elapsed < refresh_interval
}

fn is_within_stale_horizon(fetched_at: Timestamp, now: Timestamp, stale_ttl: Option<Duration>) -> bool {
    if now.as_second().saturating_sub(fetched_at.as_second()) < -MAX_FUTURE_CLOCK_SKEW_SECS {
        return false;
    }
    let Some(limit) = stale_ttl else {
        return true;
    };
    if limit.is_zero() {
        return false;
    }
    let Ok(elapsed) = now.duration_since(fetched_at).try_into() else {
        return true;
    };
    let elapsed: Duration = elapsed;
    elapsed < limit
}
