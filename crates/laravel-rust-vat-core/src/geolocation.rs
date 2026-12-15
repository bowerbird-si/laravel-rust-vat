//! IP-to-country geolocation clients (`ip2c.org` and `ip2country.info`).
//!
//! PHP equivalents: `Ibericode\Vat\Geolocator`, `Ibericode\Vat\Geolocation\GeolocatorInterface`,
//! `Ibericode\Vat\Geolocation\IP2C`, and `Ibericode\Vat\Geolocation\IP2Country`.

use std::net::IpAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use url::Url;

use crate::rates::read_bounded_client_body;
use crate::{BoxFuture, ClientError, VatError};

/// Default base URL for `ip2c.org`.
pub const DEFAULT_IP2C_BASE_URL: &str = "https://ip2c.org";

/// Default base URL for `ip2country.info` (deprecated upstream since Dec 2022).
pub const DEFAULT_IP2COUNTRY_BASE_URL: &str = "https://api.ip2country.info";

/// Default geolocation HTTP request timeout (10 seconds).
pub const DEFAULT_GEOLOCATION_TIMEOUT: Duration = Duration::from_secs(10);

/// Default geolocation response byte cap (16 KiB).
pub const DEFAULT_GEOLOCATION_MAX_BYTES: usize = 16 * 1024;

/// Default maximum same-origin HTTPS redirects for geolocation requests (3, matching PHP).
pub const DEFAULT_GEOLOCATION_MAX_REDIRECTS: usize = 3;

/// Supported IP geolocation providers.
///
/// PHP equivalent: service names passed to `Geolocator::__construct(string $service = 'ip2c.org')`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum GeolocationService {
    /// `ip2c.org` (default).
    #[default]
    Ip2c,
    /// `ip2country.info` (deprecated upstream since Dec 2022).
    Ip2Country,
}

impl GeolocationService {
    /// Returns the upstream PHP service name (`"ip2c.org"` or `"ip2country.info"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ip2c => "ip2c.org",
            Self::Ip2Country => "ip2country.info",
        }
    }
}

impl FromStr for GeolocationService {
    type Err = VatError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "ip2c.org" => Ok(Self::Ip2c),
            "ip2country.info" => Ok(Self::Ip2Country),
            other => Err(VatError::InvalidGeolocationService(other.to_owned())),
        }
    }
}

/// Async geolocation provider interface.
///
/// PHP equivalent: `Ibericode\Vat\Geolocation\GeolocatorInterface`.
pub trait GeolocatorClient: Send + Sync {
    /// Resolves `ip_address` to an uppercase ISO-3166-1-alpha2 country code, or `Ok(None)`
    /// when the IP cannot be located or is empty/invalid.
    ///
    /// PHP equivalent: `GeolocatorInterface::locateIpAddress()`.
    fn locate_ip_address<'a>(
        &'a self,
        ip_address: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, ClientError>>;
}

impl<T: GeolocatorClient + ?Sized> GeolocatorClient for Arc<T> {
    fn locate_ip_address<'a>(
        &'a self,
        ip_address: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, ClientError>> {
        (**self).locate_ip_address(ip_address)
    }
}

/// Parses an `ip2c.org` semicolon-delimited response body (for example `"1;US;USA;United States"`).
///
/// Requires status code `"1"` (found in ip2c.org's protocol) and a 2-letter uppercase ASCII
/// country code other than `"ZZ"`.
///
/// PHP equivalent: response parsing inside `Geolocation\IP2C::locateIpAddress()`.
#[must_use]
pub fn parse_ip2c_response(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split(';');
    let status = parts.next()?;
    if status != "1" {
        return None;
    }
    let code = parts.next()?;
    validate_returned_country_code(code)
}

/// Parses an `ip2country.info` JSON response body (`{"countryCode": "US"}`).
///
/// Returns `None` on invalid JSON, missing/non-string `countryCode`, `"ZZ"`, or non-ISO codes.
///
/// PHP equivalent: response parsing inside `Geolocation\IP2Country::locateIpAddress()`.
#[must_use]
pub fn parse_ip2country_response(body: &[u8]) -> Option<String> {
    if body.is_empty() || body.len() > DEFAULT_GEOLOCATION_MAX_BYTES {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let code = value.as_object()?.get("countryCode")?.as_str()?;
    validate_returned_country_code(code)
}

fn validate_returned_country_code(code: &str) -> Option<String> {
    if code == "ZZ" || code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    Some(code.to_owned())
}

/// Validates and canonicalizes an IP address string before building an outbound geolocation URL.
///
/// Rejecting non-IP strings prevents path traversal and query injection against remote endpoints.
fn parse_validated_ip(ip_address: &str) -> Option<IpAddr> {
    if ip_address.is_empty() || ip_address.len() > 128 || !ip_address.is_ascii() {
        return None;
    }
    IpAddr::from_str(ip_address).ok()
}

fn build_geo_http_client(
    base_url: &str,
    timeout: Duration,
    max_response_bytes: usize,
    allow_insecure_http: bool,
) -> Result<(reqwest::Client, Url), ClientError> {
    if timeout.is_zero() {
        return Err(ClientError::InvalidConfig(
            "geolocation timeout must be greater than zero".to_owned(),
        ));
    }
    if max_response_bytes == 0 {
        return Err(ClientError::InvalidConfig(
            "geolocation max_response_bytes must be greater than zero".to_owned(),
        ));
    }

    let parsed = Url::parse(base_url)
        .map_err(|err| ClientError::InvalidConfig(format!("invalid geolocation base URL: {err}")))?;
    match parsed.scheme() {
        "https" => {}
        "http" if allow_insecure_http => {}
        other => {
            return Err(ClientError::InvalidConfig(format!(
                "geolocation URL must use https (got {other})"
            )));
        }
    }

    let max_redirects = DEFAULT_GEOLOCATION_MAX_REDIRECTS;
    let expected_origin = parsed.origin();
    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= max_redirects {
            return attempt.error("too many redirects");
        }
        if !allow_insecure_http && attempt.url().scheme() != "https" {
            return attempt.error("redirect to non-https URL rejected");
        }
        if attempt.url().origin() != expected_origin {
            return attempt.error("cross-origin redirect rejected");
        }
        attempt.follow()
    });

    let http = reqwest::Client::builder()
        .redirect(redirect_policy)
        .connect_timeout(timeout)
        .timeout(timeout)
        .build()
        .map_err(|err| ClientError::InvalidConfig(format!("failed to build HTTP client: {err}")))?;

    Ok((http, parsed))
}

/// HTTP geolocation client backed by `ip2c.org`.
///
/// PHP equivalent: `Ibericode\Vat\Geolocation\IP2C`.
#[derive(Debug, Clone)]
pub struct HttpIp2cClient {
    http: reqwest::Client,
    base_url: Url,
    max_response_bytes: usize,
}

impl HttpIp2cClient {
    /// Creates a client using `https://ip2c.org` and default timeouts/limits.
    ///
    /// # Errors
    ///
    /// Returns [`ClientError::InvalidConfig`] if the HTTP client cannot be built.
    pub fn new() -> Result<Self, ClientError> {
        Self::with_options(
            DEFAULT_IP2C_BASE_URL,
            DEFAULT_GEOLOCATION_TIMEOUT,
            DEFAULT_GEOLOCATION_MAX_BYTES,
            false,
        )
    }

    /// Creates a client with explicit base URL, timeout, response size cap, and HTTP scheme toggle.
    ///
    /// # Errors
    ///
    /// Returns [`ClientError::InvalidConfig`] on invalid configuration.
    pub fn with_options(
        base_url: &str,
        timeout: Duration,
        max_response_bytes: usize,
        allow_insecure_http: bool,
    ) -> Result<Self, ClientError> {
        let (http, base_url) =
            build_geo_http_client(base_url, timeout, max_response_bytes, allow_insecure_http)?;
        Ok(Self {
            http,
            base_url,
            max_response_bytes,
        })
    }
}

impl GeolocatorClient for HttpIp2cClient {
    fn locate_ip_address<'a>(
        &'a self,
        ip_address: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, ClientError>> {
        Box::pin(async move {
            let Some(ip) = parse_validated_ip(ip_address) else {
                return Ok(None);
            };
            let mut url = self.base_url.clone();
            url.set_path(&format!("/{ip}"));

            let response = match self.http.get(url).send().await {
                Ok(resp) => resp,
                Err(_) => return Ok(None),
            };
            if !response.status().is_success() {
                return Ok(None);
            }
            let body = read_bounded_client_body(response, self.max_response_bytes).await?;
            let Ok(text) = std::str::from_utf8(&body) else {
                return Ok(None);
            };
            Ok(parse_ip2c_response(text))
        })
    }
}

/// HTTP geolocation client backed by `ip2country.info` (deprecated upstream since Dec 2022).
///
/// PHP equivalent: `Ibericode\Vat\Geolocation\IP2Country`.
#[derive(Debug, Clone)]
pub struct HttpIp2CountryClient {
    http: reqwest::Client,
    base_url: Url,
    max_response_bytes: usize,
}

impl HttpIp2CountryClient {
    /// Creates a client using `https://api.ip2country.info` and default timeouts/limits.
    ///
    /// # Errors
    ///
    /// Returns [`ClientError::InvalidConfig`] if the HTTP client cannot be built.
    pub fn new() -> Result<Self, ClientError> {
        Self::with_options(
            DEFAULT_IP2COUNTRY_BASE_URL,
            DEFAULT_GEOLOCATION_TIMEOUT,
            DEFAULT_GEOLOCATION_MAX_BYTES,
            false,
        )
    }

    /// Creates a client with explicit base URL, timeout, response size cap, and HTTP scheme toggle.
    ///
    /// # Errors
    ///
    /// Returns [`ClientError::InvalidConfig`] on invalid configuration.
    pub fn with_options(
        base_url: &str,
        timeout: Duration,
        max_response_bytes: usize,
        allow_insecure_http: bool,
    ) -> Result<Self, ClientError> {
        let (http, base_url) =
            build_geo_http_client(base_url, timeout, max_response_bytes, allow_insecure_http)?;
        Ok(Self {
            http,
            base_url,
            max_response_bytes,
        })
    }
}

impl GeolocatorClient for HttpIp2CountryClient {
    fn locate_ip_address<'a>(
        &'a self,
        ip_address: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, ClientError>> {
        Box::pin(async move {
            let Some(ip) = parse_validated_ip(ip_address) else {
                return Ok(None);
            };
            let mut url = self.base_url.clone();
            url.set_path("/ip");
            url.set_query(Some(&ip.to_string()));

            let response = match self.http.get(url).send().await {
                Ok(resp) => resp,
                Err(_) => return Ok(None),
            };
            if !response.status().is_success() {
                return Ok(None);
            }
            let body = read_bounded_client_body(response, self.max_response_bytes).await?;
            Ok(parse_ip2country_response(&body))
        })
    }
}

/// High-level IP geolocation facade selecting a provider by name or custom client.
///
/// PHP equivalent: `Ibericode\Vat\Geolocator`.
pub struct Geolocator {
    service: Option<GeolocationService>,
    client: Arc<dyn GeolocatorClient>,
}

impl std::fmt::Debug for Geolocator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Geolocator")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

impl Geolocator {
    /// Creates a [`Geolocator`] for the default service (`ip2c.org`).
    ///
    /// PHP equivalent: `new Geolocator()`.
    ///
    /// # Errors
    ///
    /// Returns [`VatError::Client`] if the HTTP client cannot be initialized.
    pub fn new() -> Result<Self, VatError> {
        Self::for_service(GeolocationService::Ip2c)
    }

    /// Creates a [`Geolocator`] from a PHP service name (`"ip2c.org"` or `"ip2country.info"`).
    ///
    /// PHP equivalent: `new Geolocator($service)`.
    ///
    /// # Errors
    ///
    /// Returns [`VatError::InvalidGeolocationService`] if `service` is unknown, or
    /// [`VatError::Client`] if HTTP client construction fails.
    pub fn from_service_name(service: &str) -> Result<Self, VatError> {
        let parsed = GeolocationService::from_str(service)?;
        Self::for_service(parsed)
    }

    /// Creates a [`Geolocator`] for a [`GeolocationService`] variant.
    ///
    /// # Errors
    ///
    /// Returns [`VatError::Client`] if HTTP client construction fails.
    pub fn for_service(service: GeolocationService) -> Result<Self, VatError> {
        let client: Arc<dyn GeolocatorClient> = match service {
            GeolocationService::Ip2c => Arc::new(HttpIp2cClient::new()?),
            GeolocationService::Ip2Country => Arc::new(HttpIp2CountryClient::new()?),
        };
        Ok(Self {
            service: Some(service),
            client,
        })
    }

    /// Creates a [`Geolocator`] backed by a custom [`GeolocatorClient`].
    #[must_use]
    pub fn with_client(client: impl GeolocatorClient + 'static) -> Self {
        Self {
            service: None,
            client: Arc::new(client),
        }
    }

    /// Returns the selected built-in [`GeolocationService`], or `None` for custom clients.
    #[must_use]
    pub const fn service(&self) -> Option<GeolocationService> {
        self.service
    }

    /// Resolves `ip_address` to an uppercase ISO-3166-1-alpha2 country code, or `Ok(None)`.
    ///
    /// Empty or non-IP strings return `Ok(None)` without contacting any remote service.
    ///
    /// PHP equivalent: `Geolocator::locateIpAddress()`.
    ///
    /// # Errors
    ///
    /// Returns [`ClientError`] only when a remote response violates the size limit.
    pub async fn locate_ip_address(&self, ip_address: &str) -> Result<Option<String>, ClientError> {
        if parse_validated_ip(ip_address).is_none() {
            return Ok(None);
        }
        self.client.locate_ip_address(ip_address).await
    }
}
