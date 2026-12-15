//! Typed error definitions for `laravel-rust-vat-core`.
//!
//! PHP equivalents: `Ibericode\Vat\Exception`, `Ibericode\Vat\Clients\ClientException`,
//! `Ibericode\Vat\Vies\ViesException`, and `Ibericode\Vat\Vies\ViesServiceUnavailableException`.

use thiserror::Error;

/// Maximum byte length for untrusted remote or caller text embedded into public error messages.
pub(crate) const MAX_ERROR_DETAIL_BYTES: usize = 128;

/// Sanitizes and bounds untrusted text so `Display` output stays single-line and strictly within
/// [`MAX_ERROR_DETAIL_BYTES`] bytes (including any `"..."` truncation suffix).
pub(crate) fn sanitize_error_detail(raw: &str) -> String {
    const ELLIPSIS: &str = "...";
    let mut cleaned = String::new();
    for ch in raw.chars() {
        let safe = if ch.is_control() || matches!(ch, '\u{0085}' | '\u{2028}' | '\u{2029}') {
            ' '
        } else {
            ch
        };
        cleaned.push(safe);
    }
    let trimmed = cleaned.trim();
    if trimmed.len() <= MAX_ERROR_DETAIL_BYTES {
        return trimmed.to_owned();
    }

    let prefix_budget = MAX_ERROR_DETAIL_BYTES.saturating_sub(ELLIPSIS.len());
    let mut out = String::with_capacity(MAX_ERROR_DETAIL_BYTES);
    for ch in trimmed.chars() {
        if out.len() + ch.len_utf8() > prefix_budget {
            break;
        }
        out.push(ch);
    }
    out.push_str(ELLIPSIS);
    out
}

/// Top-level error returned by VAT country, rate, and geolocation operations.
///
/// PHP equivalent: `Ibericode\Vat\Exception`.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum VatError {
    /// The supplied ISO-3166-1-alpha2 country code is not recognized.
    #[error("invalid country code {}", sanitize_error_detail(.0))]
    InvalidCountryCode(String),

    /// No rate period covers the requested country on the requested date.
    #[error("unable to find a rate for country {} on {}", sanitize_error_detail(.country), sanitize_error_detail(.date))]
    RateNotFound {
        /// The requested country code.
        country: String,
        /// The requested date formatted in ISO-8601.
        date: String,
    },

    /// The requested rate level (for example `"standard"` or `"reduced"`) is not defined in the resolved period.
    #[error("invalid rate level: {}", sanitize_error_detail(.0))]
    InvalidRateLevel(String),

    /// The requested geolocation service name is not recognized.
    #[error("invalid geolocation service: {}", sanitize_error_detail(.0))]
    InvalidGeolocationService(String),

    /// The remote rates or geolocation client failed.
    #[error(transparent)]
    Client(#[from] ClientError),

    /// The EC VIES verification service returned an error or was unavailable.
    #[error(transparent)]
    Vies(#[from] ViesError),

    /// Reading or writing the rates cache store failed.
    #[error("rates cache error: {}", sanitize_error_detail(.0))]
    Cache(String),
}

/// Error returned by remote VAT rates or geolocation HTTP clients.
///
/// PHP equivalent: `Ibericode\Vat\Clients\ClientException`.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ClientError {
    /// Transport failure or non-success HTTP status from the remote service.
    #[error("HTTP client error (status {status:?}): {}", sanitize_error_detail(.message))]
    Http {
        /// HTTP status code if a response was received.
        status: Option<u16>,
        /// Bounded, single-line diagnostic description.
        message: String,
    },

    /// The HTTP request exceeded its configured timeout.
    #[error("HTTP request timed out")]
    Timeout,

    /// The remote response exceeded the configured byte limit.
    #[error("response exceeded maximum allowed size of {limit} bytes")]
    ResponseTooLarge {
        /// Configured response body cap in bytes.
        limit: usize,
    },

    /// The remote payload could not be parsed or failed structural validation.
    #[error("malformed response: {}", sanitize_error_detail(.0))]
    MalformedResponse(String),

    /// Client configuration is invalid (for example, non-HTTPS URL without opt-in).
    #[error("invalid client configuration: {}", sanitize_error_detail(.0))]
    InvalidConfig(String),
}

/// Error returned by the European Commission VIES SOAP client.
///
/// PHP equivalents: `Ibericode\Vat\Vies\ViesException` and
/// `Ibericode\Vat\Vies\ViesServiceUnavailableException`.
///
/// Callers must never treat any [`ViesError`] variant as a valid VAT number.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ViesError {
    /// Transient VIES outage, throttling, or member-state timeout.
    ///
    /// PHP equivalent: `Ibericode\Vat\Vies\ViesServiceUnavailableException`.
    /// Callers should retry with backoff rather than marking the VAT number as invalid or valid.
    #[error("VIES service unavailable ({:?}): {}", .code.as_deref().map(sanitize_error_detail), sanitize_error_detail(.message))]
    ServiceUnavailable {
        /// Optional bounded SOAP fault code or HTTP status marker.
        code: Option<String>,
        /// Bounded, single-line fault description.
        message: String,
    },

    /// Definitive SOAP fault returned by VIES (for example `INVALID_INPUT`).
    ///
    /// PHP equivalent: `Ibericode\Vat\Vies\ViesException`.
    #[error("VIES fault ({:?}): {}", .code.as_deref().map(sanitize_error_detail), sanitize_error_detail(.message))]
    Fault {
        /// Optional bounded SOAP fault code.
        code: Option<String>,
        /// Bounded, single-line fault description.
        message: String,
    },

    /// The VIES response XML was malformed, contained forbidden DTD/entity constructs,
    /// mismatched the requested VAT identity, or omitted a valid `<valid>` boolean element.
    #[error("malformed VIES response: {}", sanitize_error_detail(.0))]
    MalformedResponse(String),

    /// The country code or VAT number failed pre-request input validation.
    #[error("invalid VIES request input: {}", sanitize_error_detail(.0))]
    InvalidInput(String),

    /// Underlying HTTP transport or unexpected HTTP status failure.
    #[error("VIES HTTP error (status {status:?}): {}", sanitize_error_detail(.message))]
    Http {
        /// HTTP status code if received.
        status: Option<u16>,
        /// Bounded, single-line diagnostic description.
        message: String,
    },

    /// The VIES HTTP request exceeded its configured timeout.
    #[error("VIES request timed out")]
    Timeout,

    /// The VIES HTTP response exceeded the configured byte limit.
    #[error("VIES response exceeded maximum allowed size of {limit} bytes")]
    ResponseTooLarge {
        /// Configured response body cap in bytes.
        limit: usize,
    },

    /// Client configuration is invalid.
    #[error("invalid VIES client configuration: {}", sanitize_error_detail(.0))]
    InvalidConfig(String),
}

impl ViesError {
    /// Returns `true` when this error represents a transient VIES unavailability
    /// (mirroring `instanceof ViesServiceUnavailableException` in PHP).
    #[must_use]
    pub const fn is_unavailable(&self) -> bool {
        matches!(self, Self::ServiceUnavailable { .. } | Self::Timeout)
    }

    /// Returns a static, log-safe category string for structured diagnostics.
    #[must_use]
    pub const fn category(&self) -> &'static str {
        match self {
            Self::ServiceUnavailable { .. } => "service_unavailable",
            Self::Fault { .. } => "fault",
            Self::MalformedResponse(_) => "malformed_response",
            Self::InvalidInput(_) => "invalid_input",
            Self::Http { .. } => "http",
            Self::Timeout => "timeout",
            Self::ResponseTooLarge { .. } => "response_too_large",
            Self::InvalidConfig(_) => "invalid_config",
        }
    }
}
