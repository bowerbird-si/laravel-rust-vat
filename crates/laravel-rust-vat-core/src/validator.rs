//! EU VAT number, ISO country code, and public IP address validation.
//!
//! PHP equivalent: `Ibericode\Vat\Validator`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use crate::{Countries, HttpViesClient, ViesClient, ViesError, ViesResponse, verify_vies_response_identity};

/// Maximum accepted raw VAT number length in bytes before rejecting input.
pub const MAX_VAT_INPUT_BYTES: usize = 64;

/// Maximum accepted raw IP address length in bytes before rejecting input.
pub const MAX_IP_INPUT_BYTES: usize = 128;

/// Validates an ISO-3166-1-alpha2 country code (case-sensitive, including `XI`).
///
/// PHP equivalent: `Validator::validateCountryCode()`.
///
/// ```
/// use laravel_rust_vat_core::validate_country_code;
///
/// assert!(validate_country_code("NL"));
/// assert!(validate_country_code("XI"));
/// assert!(!validate_country_code("nl"));
/// assert!(!validate_country_code("EL"));
/// ```
#[must_use]
pub fn validate_country_code(country_code: &str) -> bool {
    Countries::new().has_country_code(country_code)
}

/// Validates that `ip_address` is a public IPv4 or IPv6 address.
///
/// Matches PHP 8.4 `filter_var($ip, FILTER_VALIDATE_IP, FILTER_FLAG_NO_PRIV_RANGE | FILTER_FLAG_NO_RES_RANGE)`:
/// - Rejects empty strings, whitespace, zone IDs (`%eth0`), and IPv4 leading zeros (`08.8.8.8`).
/// - Rejects private and reserved IPv4 ranges: `0.0.0.0/8`, `10.0.0.0/8`, `127.0.0.0/8`,
///   `169.254.0.0/16`, `172.16.0.0/12`, `192.168.0.0/16`, and `240.0.0.0/4`.
/// - Rejects IPv6 `::`, `::1`, `::ffff:0:0/96`, `::/96` in dotted-quad form, `fc00::/7`, and `fe80::/10`.
///
/// PHP equivalent: `Validator::validateIpAddress()`.
///
/// ```
/// use laravel_rust_vat_core::validate_ip_address;
///
/// assert!(validate_ip_address("192.0.2.1"));
/// assert!(validate_ip_address("2001:db8::1"));
/// assert!(!validate_ip_address("192.168.1.10"));
/// assert!(!validate_ip_address("::1"));
/// ```
#[must_use]
pub fn validate_ip_address(ip_address: &str) -> bool {
    if ip_address.is_empty() || ip_address.len() > MAX_IP_INPUT_BYTES || !ip_address.is_ascii() {
        return false;
    }

    let Ok(addr) = IpAddr::from_str(ip_address) else {
        return false;
    };

    match addr {
        IpAddr::V4(v4) => is_public_php_ipv4(v4),
        IpAddr::V6(v6) => is_public_php_ipv6(v6, ip_address),
    }
}

fn is_public_php_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    // 0.0.0.0/8
    if a == 0 {
        return false;
    }
    // 10.0.0.0/8
    if a == 10 {
        return false;
    }
    // 127.0.0.0/8
    if a == 127 {
        return false;
    }
    // 169.254.0.0/16
    if a == 169 && b == 254 {
        return false;
    }
    // 172.16.0.0/12
    if a == 172 && (16..=31).contains(&b) {
        return false;
    }
    // 192.168.0.0/16
    if a == 192 && b == 168 {
        return false;
    }
    // 240.0.0.0/4 (includes 255.255.255.255)
    if a >= 240 {
        return false;
    }
    true
}

fn is_public_php_ipv6(ip: Ipv6Addr, raw: &str) -> bool {
    let s = ip.segments();
    // :: and ::1
    if ip.is_unspecified() || ip.is_loopback() {
        return false;
    }
    // ::ffff:0:0/96 (IPv4-mapped IPv6, both hex and dotted-quad)
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0xffff {
        return false;
    }
    // ::/96 written with embedded IPv4 dotted-quad (e.g. ::192.0.2.1)
    if s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0 && raw.contains('.') {
        return false;
    }
    // fc00::/7 (ULA private)
    if (s[0] & 0xfe00) == 0xfc00 {
        return false;
    }
    // fe80::/10 (link-local)
    if (s[0] & 0xffc0) == 0xfe80 {
        return false;
    }
    true
}

/// Validates a VAT number's syntax against the 29 EU / VIES country prefix formats.
///
/// Normalizes ASCII case before matching. Rejects trailing newlines and control characters
/// (unlike PHP's PCRE `$` anchor). Does not check whether the number was actually issued by a
/// tax authority; use [`Validator::validate_vat_number`] for VIES existence verification.
///
/// PHP equivalent: `Validator::validateVatNumberFormat()`.
///
/// ```
/// use laravel_rust_vat_core::validate_vat_number_format;
///
/// assert!(validate_vat_number_format("NL000000000B00"));
/// assert!(validate_vat_number_format("nl000000000b00"));
/// assert!(validate_vat_number_format("EL000000000"));
/// assert!(!validate_vat_number_format("GR000000000"));
/// assert!(!validate_vat_number_format("DE000000000\n"));
/// ```
#[must_use]
pub fn validate_vat_number_format(vat_number: &str) -> bool {
    parse_vat_number(vat_number).is_some()
}

/// Validates and splits a VAT number into its normalized uppercase `(country_prefix, number)` pair.
///
/// Returns `None` if the input does not match any of the 29 EU / VIES formats.
///
/// ```
/// use laravel_rust_vat_core::parse_vat_number;
///
/// assert_eq!(
///     parse_vat_number("nl000000000b00"),
///     Some(("NL".to_owned(), "000000000B00".to_owned()))
/// );
/// assert_eq!(parse_vat_number("GR000000000"), None);
/// ```
#[must_use]
pub fn parse_vat_number(vat_number: &str) -> Option<(String, String)> {
    if vat_number.len() < 4 || vat_number.len() > MAX_VAT_INPUT_BYTES || !vat_number.is_ascii() {
        return None;
    }

    let upper = vat_number.to_ascii_uppercase();
    let (country, number) = upper.split_at(2);
    if matches_country_pattern(country, number.as_bytes()) {
        Some((country.to_owned(), number.to_owned()))
    } else {
        None
    }
}

fn is_alnum_upper(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit()
}

fn all_digits(bytes: &[u8]) -> bool {
    bytes.iter().all(u8::is_ascii_digit)
}

fn take_digits(bytes: &[u8], pos: &mut usize, count: usize) -> bool {
    let end = match pos.checked_add(count) {
        Some(end) if end <= bytes.len() => end,
        _ => return false,
    };
    if bytes[*pos..end].iter().all(u8::is_ascii_digit) {
        *pos = end;
        true
    } else {
        false
    }
}

fn matches_dk(b: &[u8]) -> bool {
    // (\d{2} ?){3}\d{2}
    let mut pos = 0;
    for _ in 0..3 {
        if !take_digits(b, &mut pos, 2) {
            return false;
        }
        if b.get(pos) == Some(&b' ') {
            pos += 1;
        }
    }
    take_digits(b, &mut pos, 2) && pos == b.len()
}

fn matches_xi(b: &[u8]) -> bool {
    // (\d{3} ?\d{4} ?\d{2}( ?\d{3})?|[A-Z\d]{5})
    if b.len() == 5 && b.iter().copied().all(is_alnum_upper) {
        return true;
    }
    let mut pos = 0;
    if !take_digits(b, &mut pos, 3) {
        return false;
    }
    if b.get(pos) == Some(&b' ') {
        pos += 1;
    }
    if !take_digits(b, &mut pos, 4) {
        return false;
    }
    if b.get(pos) == Some(&b' ') {
        pos += 1;
    }
    if !take_digits(b, &mut pos, 2) {
        return false;
    }
    if pos == b.len() {
        return true;
    }
    if b.get(pos) == Some(&b' ') {
        pos += 1;
    }
    take_digits(b, &mut pos, 3) && pos == b.len()
}

fn matches_country_pattern(country: &str, b: &[u8]) -> bool {
    match country {
        // U[A-Z\d]{8}
        "AT" => b.len() == 9 && b[0] == b'U' && b[1..].iter().copied().all(is_alnum_upper),
        // (0|1)\d{9}
        "BE" => b.len() == 10 && (b[0] == b'0' || b[0] == b'1') && all_digits(&b[1..]),
        // \d{9,10}
        "BG" => (9..=10).contains(&b.len()) && all_digits(b),
        // \d{8}[A-Z]
        "CY" => b.len() == 9 && all_digits(&b[..8]) && b[8].is_ascii_uppercase(),
        // \d{8,10}
        "CZ" => (8..=10).contains(&b.len()) && all_digits(b),
        // \d{9}
        "DE" | "EE" | "EL" | "EU" | "PT" => b.len() == 9 && all_digits(b),
        // (\d{2} ?){3}\d{2}
        "DK" => matches_dk(b),
        // ([A-Z]\d{7}[A-Z]|\d{8}[A-Z]|[A-Z]\d{8})
        "ES" => {
            b.len() == 9
                && ((b[0].is_ascii_uppercase() && all_digits(&b[1..8]) && b[8].is_ascii_uppercase())
                    || (all_digits(&b[..8]) && b[8].is_ascii_uppercase())
                    || (b[0].is_ascii_uppercase() && all_digits(&b[1..])))
        }
        // \d{8}
        "FI" | "HU" | "LU" | "MT" | "SI" => b.len() == 8 && all_digits(b),
        // [A-Z\d]{2}\d{9}
        "FR" => b.len() == 11 && is_alnum_upper(b[0]) && is_alnum_upper(b[1]) && all_digits(&b[2..]),
        // \d{11}
        "HR" | "IT" | "LV" => b.len() == 11 && all_digits(b),
        // ((\d{7}[A-Z]{1,2})|(\d[A-Z]\d{5}[A-Z]))
        "IE" => match b.len() {
            8 => {
                (all_digits(&b[..7]) && b[7].is_ascii_uppercase())
                    || (b[0].is_ascii_digit()
                        && b[1].is_ascii_uppercase()
                        && all_digits(&b[2..7])
                        && b[7].is_ascii_uppercase())
            }
            9 => all_digits(&b[..7]) && b[7].is_ascii_uppercase() && b[8].is_ascii_uppercase(),
            _ => false,
        },
        // (\d{9}|\d{12})
        "LT" => (b.len() == 9 || b.len() == 12) && all_digits(b),
        // \d{9}B\d{2}
        "NL" => b.len() == 12 && all_digits(&b[..9]) && b[9] == b'B' && all_digits(&b[10..]),
        // \d{10}
        "PL" | "SK" => b.len() == 10 && all_digits(b),
        // \d{2,10}
        "RO" => (2..=10).contains(&b.len()) && all_digits(b),
        // \d{12}
        "SE" => b.len() == 12 && all_digits(b),
        // (\d{3} ?\d{4} ?\d{2}( ?\d{3})?|[A-Z\d]{5})
        "XI" => matches_xi(b),
        _ => false,
    }
}

/// Validates EU VAT numbers (format and VIES existence), ISO country codes, and public IP addresses.
///
/// PHP equivalent: `Ibericode\Vat\Validator`.
///
/// ```
/// use laravel_rust_vat_core::{MockViesClient, Validator};
///
/// # async fn example() -> Result<(), laravel_rust_vat_core::ViesError> {
/// let validator = Validator::new(MockViesClient::always_valid());
/// assert!(validator.validate_vat_number_format("NL000000000B00"));
/// assert!(validator.validate_vat_number("NL000000000B00").await?);
/// assert!(!validator.validate_vat_number("GR000000000").await?);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Validator<C = HttpViesClient> {
    client: C,
}

impl Validator<HttpViesClient> {
    /// Creates a `Validator` backed by a default [`HttpViesClient`] (10-second timeout).
    ///
    /// # Errors
    ///
    /// Returns [`ViesError::InvalidConfig`] if the underlying HTTP client cannot be initialized.
    pub fn with_default_vies() -> Result<Self, ViesError> {
        Ok(Self {
            client: HttpViesClient::builder().build()?,
        })
    }
}

impl<C> Validator<C> {
    /// Creates a `Validator` using the provided [`ViesClient`] implementation.
    ///
    /// PHP equivalent: `new Validator($client)`.
    #[must_use]
    pub const fn new(client: C) -> Self {
        Self { client }
    }

    /// Returns a reference to the underlying VIES client.
    #[must_use]
    pub const fn client(&self) -> &C {
        &self.client
    }

    /// Checks whether `country_code` is a valid ISO-3166-1-alpha2 code (case-sensitive).
    ///
    /// PHP equivalent: `Validator::validateCountryCode()`.
    #[must_use]
    pub fn validate_country_code(&self, country_code: &str) -> bool {
        validate_country_code(country_code)
    }

    /// Checks whether `ip_address` is a valid public IPv4 or IPv6 address.
    ///
    /// PHP equivalent: `Validator::validateIpAddress()`.
    #[must_use]
    pub fn validate_ip_address(&self, ip_address: &str) -> bool {
        validate_ip_address(ip_address)
    }

    /// Checks whether `vat_number` matches one of the 29 EU / VIES format patterns.
    ///
    /// Does not contact VIES. PHP equivalent: `Validator::validateVatNumberFormat()`.
    #[must_use]
    pub fn validate_vat_number_format(&self, vat_number: &str) -> bool {
        validate_vat_number_format(vat_number)
    }
}

impl<C: ViesClient + Sync> Validator<C> {
    /// Validates a VAT number by format first, then verifies existence through VIES.
    ///
    /// Short-circuits and returns `Ok(false)` without calling VIES when the format is invalid.
    /// Propagates [`ViesError`] (including [`ViesError::ServiceUnavailable`]) when VIES fails;
    /// never treats an outage as valid.
    ///
    /// PHP equivalent: `Validator::validateVatNumber()`.
    ///
    /// # Errors
    ///
    /// Returns [`ViesError`] when VIES returns a SOAP fault, is unavailable, times out, or
    /// produces a malformed response.
    pub async fn validate_vat_number(&self, vat_number: &str) -> Result<bool, ViesError> {
        let Some((country, number)) = parse_vat_number(vat_number) else {
            return Ok(false);
        };
        self.client.check_vat(&country, &number).await
    }

    /// Validates a VAT number by format first, then returns the full [`ViesResponse`] from VIES.
    ///
    /// Returns `Ok(None)` without calling VIES when the format is invalid.
    ///
    /// # Errors
    ///
    /// Returns [`ViesError`] when VIES fails or is unavailable.
    pub async fn validate_vat_number_info(
        &self,
        vat_number: &str,
    ) -> Result<Option<ViesResponse>, ViesError> {
        let Some((country, number)) = parse_vat_number(vat_number) else {
            return Ok(None);
        };
        let info = self.client.get_info(&country, &number).await?;
        verify_vies_response_identity(&country, &number, &info)?;
        Ok(Some(info))
    }
}
