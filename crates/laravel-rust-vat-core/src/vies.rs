//! European Commission VIES SOAP client, XML parser, and mock client.
//!
//! PHP equivalents: `Ibericode\Vat\Vies\Client`, `Ibericode\Vat\Vies\ViesException`, and
//! `Ibericode\Vat\Vies\ViesServiceUnavailableException`.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::ViesError;

/// Default EC VIES SOAP 1.1 endpoint URL.
pub const DEFAULT_VIES_ENDPOINT: &str = "https://ec.europa.eu/taxation_customs/vies/services/checkVatService";

/// Default VIES request timeout (10 seconds, matching PHP `Vies\Client::__construct(int $timeout = 10)`).
pub const DEFAULT_VIES_TIMEOUT: Duration = Duration::from_secs(10);

/// Default VIES response size cap (64 KiB).
pub const DEFAULT_VIES_MAX_RESPONSE_BYTES: usize = 64 * 1024;

/// Maximum XML element nesting depth allowed when parsing VIES SOAP responses.
const MAX_XML_DEPTH: usize = 32;

/// Maximum number of XML tags processed in a single VIES SOAP response.
const MAX_XML_ELEMENTS: usize = 512;

/// Upstream VIES fault strings indicating transient unavailability.
const TRANSIENT_FAULT_STRINGS: &[&str] = &[
    "MS_UNAVAILABLE",
    "SERVICE_UNAVAILABLE",
    "TIMEOUT",
    "MS_MAX_CONCURRENT_REQ",
    "GLOBAL_MAX_CONCURRENT_REQ",
    "IP_BLOCKED",
];

/// Boxed future alias for dyn-compatible async traits.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Structured response returned by VIES `checkVat`.
///
/// PHP equivalent: the `stdClass` returned by `Vies\Client::getInfo()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ViesResponse {
    /// Two-letter VAT country prefix returned by VIES (for example `"NL"` or `"EL"`).
    pub country_code: String,
    /// VAT identifier part returned by VIES.
    pub vat_number: String,
    /// Consultation date string returned by VIES (when present).
    pub request_date: Option<String>,
    /// Whether VIES confirmed the VAT number is currently valid.
    pub valid: bool,
    /// Registered trader name returned by VIES (when disclosed by the member state).
    pub name: Option<String>,
    /// Registered trader address returned by VIES (when disclosed by the member state).
    pub address: Option<String>,
}

impl ViesResponse {
    /// Constructs a synthetic or parsed [`ViesResponse`].
    #[must_use]
    pub fn new(country_code: impl Into<String>, vat_number: impl Into<String>, valid: bool) -> Self {
        Self {
            country_code: country_code.into(),
            vat_number: vat_number.into(),
            request_date: None,
            valid,
            name: None,
            address: None,
        }
    }

    /// Sets the `request_date` field.
    #[must_use]
    pub fn with_request_date(mut self, request_date: impl Into<String>) -> Self {
        self.request_date = Some(request_date.into());
        self
    }

    /// Sets the `name` field.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the `address` field.
    #[must_use]
    pub fn with_address(mut self, address: impl Into<String>) -> Self {
        self.address = Some(address.into());
        self
    }
}

/// Returns `true` if `fault_string` matches one of the 6 transient VIES error markers
/// (ASCII case-insensitive substring match).
///
/// PHP equivalent: `ViesServiceUnavailableException::isTransientFault()`.
///
/// ```
/// use laravel_rust_vat_core::is_transient_fault;
///
/// assert!(is_transient_fault("MS_UNAVAILABLE"));
/// assert!(is_transient_fault("{ ms_unavailable } [Server]"));
/// assert!(!is_transient_fault("INVALID_INPUT"));
/// ```
#[must_use]
pub fn is_transient_fault(fault_string: &str) -> bool {
    let upper = fault_string.to_ascii_uppercase();
    TRANSIENT_FAULT_STRINGS
        .iter()
        .any(|needle| upper.contains(needle))
}

/// Async client interface for European Commission VIES checks.
///
/// PHP equivalent: `Ibericode\Vat\Vies\Client`.
pub trait ViesClient: Send + Sync {
    /// Queries VIES and returns full consultation details.
    ///
    /// PHP equivalent: `Vies\Client::getInfo()`.
    fn get_info<'a>(
        &'a self,
        country_code: &'a str,
        vat_number: &'a str,
    ) -> BoxFuture<'a, Result<ViesResponse, ViesError>>;

    /// Queries VIES and returns whether the VAT number is valid.
    ///
    /// PHP equivalent: `Vies\Client::checkVat()`.
    fn check_vat<'a>(
        &'a self,
        country_code: &'a str,
        vat_number: &'a str,
    ) -> BoxFuture<'a, Result<bool, ViesError>> {
        Box::pin(async move {
            let info = self.get_info(country_code, vat_number).await?;
            Ok(info.valid)
        })
    }
}

impl<T: ViesClient + ?Sized> ViesClient for Arc<T> {
    fn get_info<'a>(
        &'a self,
        country_code: &'a str,
        vat_number: &'a str,
    ) -> BoxFuture<'a, Result<ViesResponse, ViesError>> {
        (**self).get_info(country_code, vat_number)
    }

    fn check_vat<'a>(
        &'a self,
        country_code: &'a str,
        vat_number: &'a str,
    ) -> BoxFuture<'a, Result<bool, ViesError>> {
        (**self).check_vat(country_code, vat_number)
    }
}

impl<T: ViesClient + ?Sized> ViesClient for &T {
    fn get_info<'a>(
        &'a self,
        country_code: &'a str,
        vat_number: &'a str,
    ) -> BoxFuture<'a, Result<ViesResponse, ViesError>> {
        (**self).get_info(country_code, vat_number)
    }

    fn check_vat<'a>(
        &'a self,
        country_code: &'a str,
        vat_number: &'a str,
    ) -> BoxFuture<'a, Result<bool, ViesError>> {
        (**self).check_vat(country_code, vat_number)
    }
}

/// Builds a SOAP 1.1 `checkVat` XML request body after validating and escaping inputs.
///
/// # Errors
///
/// Returns [`ViesError::InvalidInput`] if `country_code` is not two ASCII letters or `vat_number`
/// is empty, exceeds 62 bytes, or contains control/non-ASCII characters.
pub fn build_check_vat_soap_envelope(country_code: &str, vat_number: &str) -> Result<String, ViesError> {
    if country_code.len() != 2 || !country_code.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(ViesError::InvalidInput(
            "country code must be 2 ASCII letters".to_owned(),
        ));
    }
    if vat_number.is_empty()
        || vat_number.len() > 62
        || !vat_number.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ')
    {
        return Err(ViesError::InvalidInput(
            "VAT number must be 1..=62 ASCII alphanumeric or space characters".to_owned(),
        ));
    }

    let cc = xml_escape(&country_code.to_ascii_uppercase());
    let num = xml_escape(&vat_number.to_ascii_uppercase());

    Ok(format!(
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
            "<soapenv:Envelope xmlns:soapenv=\"http://schemas.xmlsoap.org/soap/envelope/\" ",
            "xmlns:urn=\"urn:ec.europa.eu:taxud:vies:services:checkVat:types\">",
            "<soapenv:Header/>",
            "<soapenv:Body>",
            "<urn:checkVat>",
            "<urn:countryCode>{cc}</urn:countryCode>",
            "<urn:vatNumber>{num}</urn:vatNumber>",
            "</urn:checkVat>",
            "</soapenv:Body>",
            "</soapenv:Envelope>"
        ),
        cc = cc,
        num = num
    ))
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Parses a VIES SOAP XML response or fault without resolving external entities or DTDs.
///
/// Rejects `<!DOCTYPE` / `<!ENTITY`, excessive nesting depth, malformed XML, and responses
/// missing a strict `"true"` or `"false"` `<valid>` element.
///
/// # Errors
///
/// - [`ViesError::ResponseTooLarge`] if `xml.len() > DEFAULT_VIES_MAX_RESPONSE_BYTES`
/// - [`ViesError::ServiceUnavailable`] for SOAP faults matching [`is_transient_fault`]
/// - [`ViesError::Fault`] for definitive SOAP faults
/// - [`ViesError::MalformedResponse`] for invalid XML, DTD/XXE constructs, or missing `<valid>`
pub fn parse_check_vat_soap_response(xml: &[u8]) -> Result<ViesResponse, ViesError> {
    parse_check_vat_soap_response_with_limit(xml, DEFAULT_VIES_MAX_RESPONSE_BYTES)
}

/// Parses a VIES SOAP XML response with a caller-specified maximum byte limit.
///
/// # Errors
///
/// Same as [`parse_check_vat_soap_response`].
pub fn parse_check_vat_soap_response_with_limit(
    xml: &[u8],
    max_bytes: usize,
) -> Result<ViesResponse, ViesError> {
    if xml.len() > max_bytes {
        return Err(ViesError::ResponseTooLarge { limit: max_bytes });
    }
    let text = std::str::from_utf8(xml)
        .map_err(|_| ViesError::MalformedResponse("response is not valid UTF-8".to_owned()))?;

    // Reject DTD / entity declarations up front (case-insensitive) to prevent XXE / billion-laughs.
    let upper_prefix_check = text.to_ascii_uppercase();
    if upper_prefix_check.contains("<!DOCTYPE")
        || upper_prefix_check.contains("<!ENTITY")
        || upper_prefix_check.contains("<!ATTLIST")
        || upper_prefix_check.contains("<!ELEMENT")
    {
        return Err(ViesError::MalformedResponse(
            "XML DTD and entity declarations are forbidden".to_owned(),
        ));
    }

    let mut parser = SoapParser::new(text);
    parser.parse()
}

struct SoapParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    stack: Vec<String>,
    element_count: usize,
    saw_envelope: bool,
    saw_response: bool,
    saw_fault: bool,
    // Response fields
    country_code: Option<String>,
    vat_number: Option<String>,
    request_date: Option<String>,
    valid_raw: Option<String>,
    valid_count: usize,
    name: Option<String>,
    address: Option<String>,
    // Fault fields
    fault_code: Option<String>,
    fault_string: Option<String>,
}

impl<'a> SoapParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            stack: Vec::new(),
            element_count: 0,
            saw_envelope: false,
            saw_response: false,
            saw_fault: false,
            country_code: None,
            vat_number: None,
            request_date: None,
            valid_raw: None,
            valid_count: 0,
            name: None,
            address: None,
            fault_code: None,
            fault_string: None,
        }
    }

    fn parse(&mut self) -> Result<ViesResponse, ViesError> {
        // Strip optional UTF-8 BOM
        if self.src.starts_with('\u{feff}') {
            self.pos = '\u{feff}'.len_utf8();
        }

        while self.pos < self.bytes.len() {
            let next_lt = match self.src[self.pos..].find('<') {
                Some(rel) => self.pos + rel,
                None => {
                    let trailing = &self.src[self.pos..];
                    if !trailing.trim().is_empty() && self.stack.is_empty() {
                        return Err(ViesError::MalformedResponse(
                            "unexpected trailing text outside XML root".to_owned(),
                        ));
                    }
                    self.pos = self.bytes.len();
                    break;
                }
            };

            if next_lt > self.pos {
                let text_chunk = &self.src[self.pos..next_lt];
                if self.stack.is_empty() {
                    if !text_chunk.trim().is_empty() {
                        return Err(ViesError::MalformedResponse(
                            "unexpected text outside XML root".to_owned(),
                        ));
                    }
                } else {
                    let unescaped = unescape_xml(text_chunk)?;
                    self.record_text(&unescaped)?;
                }
                self.pos = next_lt;
            }

            self.parse_markup()?;
        }

        if !self.stack.is_empty() {
            return Err(ViesError::MalformedResponse("unclosed XML element".to_owned()));
        }

        if !self.saw_envelope {
            return Err(ViesError::MalformedResponse("missing SOAP Envelope".to_owned()));
        }

        if self.saw_fault && self.saw_response {
            return Err(ViesError::MalformedResponse(
                "SOAP body contains both Fault and checkVatResponse".to_owned(),
            ));
        }

        if self.saw_fault {
            let message = self
                .fault_string
                .take()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .or_else(|| self.fault_code.clone())
                .unwrap_or_else(|| "VIES SOAP fault".to_owned());
            let code = self.fault_code.take().map(|s| s.trim().to_owned());
            if is_transient_fault(&message) || code.as_deref().is_some_and(is_transient_fault) {
                return Err(ViesError::ServiceUnavailable { code, message });
            }
            return Err(ViesError::Fault { code, message });
        }

        if !self.saw_response {
            return Err(ViesError::MalformedResponse(
                "SOAP body contains neither checkVatResponse nor Fault".to_owned(),
            ));
        }

        if self.valid_count != 1 {
            return Err(ViesError::MalformedResponse(
                "VIES response is missing a unique \"valid\" field".to_owned(),
            ));
        }

        let valid = match self.valid_raw.as_deref().map(str::trim) {
            Some("true") => true,
            Some("false") => false,
            _ => {
                return Err(ViesError::MalformedResponse(
                    "VIES \"valid\" field must be strictly \"true\" or \"false\"".to_owned(),
                ));
            }
        };

        Ok(ViesResponse {
            country_code: self
                .country_code
                .take()
                .map(|s| s.trim().to_owned())
                .unwrap_or_default(),
            vat_number: self
                .vat_number
                .take()
                .map(|s| s.trim().to_owned())
                .unwrap_or_default(),
            request_date: self
                .request_date
                .take()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            valid,
            name: self.name.take().filter(|s| !s.is_empty()),
            address: self.address.take().filter(|s| !s.is_empty()),
        })
    }

    fn parse_markup(&mut self) -> Result<(), ViesError> {
        let rest = &self.src[self.pos..];
        if let Some(after_comment) = rest.strip_prefix("<!--") {
            let end = after_comment
                .find("-->")
                .ok_or_else(|| ViesError::MalformedResponse("unterminated XML comment".to_owned()))?;
            self.pos += 4 + end + 3;
            return Ok(());
        }
        if let Some(after_cdata) = rest.strip_prefix("<![CDATA[") {
            let end = after_cdata
                .find("]]>")
                .ok_or_else(|| ViesError::MalformedResponse("unterminated CDATA section".to_owned()))?;
            if self.stack.is_empty() {
                return Err(ViesError::MalformedResponse("CDATA outside XML root".to_owned()));
            }
            let cdata = &after_cdata[..end];
            self.record_text(cdata)?;
            self.pos += 9 + end + 3;
            return Ok(());
        }
        if let Some(after_pi) = rest.strip_prefix("<?") {
            let end = after_pi.find("?>").ok_or_else(|| {
                ViesError::MalformedResponse("unterminated processing instruction".to_owned())
            })?;
            self.pos += 2 + end + 2;
            return Ok(());
        }
        if rest.starts_with("<!") {
            return Err(ViesError::MalformedResponse(
                "forbidden XML declaration construct".to_owned(),
            ));
        }
        if rest.starts_with("</") {
            let close_gt = find_tag_end(rest)
                .ok_or_else(|| ViesError::MalformedResponse("unterminated closing tag".to_owned()))?;
            let raw_name = rest[2..close_gt].trim();
            let local = local_xml_name(raw_name)?;
            match self.stack.pop() {
                Some(expected) if expected == local => {}
                _ => {
                    return Err(ViesError::MalformedResponse(format!(
                        "mismatched closing tag </{local}>"
                    )));
                }
            }
            self.pos += close_gt + 1;
            return Ok(());
        }

        // Start or self-closing tag
        let close_gt = find_tag_end(rest)
            .ok_or_else(|| ViesError::MalformedResponse("unterminated start tag".to_owned()))?;
        let inner = rest[1..close_gt].trim();
        if inner.is_empty() {
            return Err(ViesError::MalformedResponse("empty XML tag".to_owned()));
        }
        let self_closing = inner.ends_with('/');
        let tag_body = if self_closing {
            inner[..inner.len() - 1].trim_end()
        } else {
            inner
        };

        let name_end = tag_body
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(tag_body.len());
        let raw_name = &tag_body[..name_end];
        let local = local_xml_name(raw_name)?.to_owned();

        self.element_count += 1;
        if self.element_count > MAX_XML_ELEMENTS {
            return Err(ViesError::MalformedResponse(
                "XML element count exceeded safety limit".to_owned(),
            ));
        }

        if self.stack.is_empty() {
            if self.saw_envelope {
                return Err(ViesError::MalformedResponse(
                    "multiple XML root elements".to_owned(),
                ));
            }
            if local != "Envelope" {
                return Err(ViesError::MalformedResponse(
                    "XML root element is not SOAP Envelope".to_owned(),
                ));
            }
            self.saw_envelope = true;
        }

        if self.stack.len() >= MAX_XML_DEPTH {
            return Err(ViesError::MalformedResponse(
                "XML nesting depth exceeded safety limit".to_owned(),
            ));
        }

        self.stack.push(local);
        self.on_element_open()?;
        if self_closing {
            self.stack.pop();
        }
        self.pos += close_gt + 1;
        Ok(())
    }

    fn on_element_open(&mut self) -> Result<(), ViesError> {
        if self.path_is(&["Envelope", "Body", "checkVatResponse"]) {
            if self.saw_response {
                return Err(ViesError::MalformedResponse(
                    "duplicate checkVatResponse element".to_owned(),
                ));
            }
            self.saw_response = true;
        } else if self.path_is(&["Envelope", "Body", "Fault"]) {
            if self.saw_fault {
                return Err(ViesError::MalformedResponse(
                    "duplicate SOAP Fault element".to_owned(),
                ));
            }
            self.saw_fault = true;
        } else if self.path_is(&["Envelope", "Body", "checkVatResponse", "valid"]) {
            self.valid_count += 1;
        }
        Ok(())
    }

    fn record_text(&mut self, text: &str) -> Result<(), ViesError> {
        if self.path_is(&["Envelope", "Body", "checkVatResponse", "countryCode"]) {
            self.country_code.get_or_insert_with(String::new).push_str(text);
        } else if self.path_is(&["Envelope", "Body", "checkVatResponse", "vatNumber"]) {
            self.vat_number.get_or_insert_with(String::new).push_str(text);
        } else if self.path_is(&["Envelope", "Body", "checkVatResponse", "requestDate"]) {
            self.request_date.get_or_insert_with(String::new).push_str(text);
        } else if self.path_is(&["Envelope", "Body", "checkVatResponse", "valid"]) {
            self.valid_raw.get_or_insert_with(String::new).push_str(text);
        } else if self.path_is(&["Envelope", "Body", "checkVatResponse", "name"]) {
            self.name.get_or_insert_with(String::new).push_str(text);
        } else if self.path_is(&["Envelope", "Body", "checkVatResponse", "address"]) {
            self.address.get_or_insert_with(String::new).push_str(text);
        } else if self.path_is(&["Envelope", "Body", "Fault", "faultcode"])
            || self.path_is(&["Envelope", "Body", "Fault", "Code", "Value"])
        {
            self.fault_code.get_or_insert_with(String::new).push_str(text);
        } else if self.path_is(&["Envelope", "Body", "Fault", "faultstring"])
            || self.path_is(&["Envelope", "Body", "Fault", "Reason", "Text"])
        {
            self.fault_string.get_or_insert_with(String::new).push_str(text);
        }
        Ok(())
    }

    fn path_is(&self, expected: &[&str]) -> bool {
        self.stack.len() == expected.len()
            && self
                .stack
                .iter()
                .zip(expected.iter())
                .all(|(actual, exp)| actual == exp)
    }
}

fn find_tag_end(rest: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in rest.bytes().enumerate().skip(1) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None if b == b'<' => return None,
            None => {}
        }
    }
    None
}

fn local_xml_name(raw: &str) -> Result<&str, ViesError> {
    if raw.is_empty() {
        return Err(ViesError::MalformedResponse("empty XML element name".to_owned()));
    }
    let mut parts = raw.split(':');
    let first = parts.next().unwrap_or("");
    let local = match parts.next() {
        Some(second) => {
            if parts.next().is_some() || first.is_empty() {
                return Err(ViesError::MalformedResponse(
                    "invalid XML qualified name".to_owned(),
                ));
            }
            second
        }
        None => first,
    };
    if local.is_empty()
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(ViesError::MalformedResponse(
            "invalid XML element name".to_owned(),
        ));
    }
    Ok(local)
}

fn unescape_xml(input: &str) -> Result<String, ViesError> {
    if !input.contains('&') {
        return Ok(input.to_owned());
    }
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    while pos < input.len() {
        let rest = &input[pos..];
        let Some(amp_rel) = rest.find('&') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..amp_rel]);
        let after_amp = &rest[amp_rel + 1..];
        let Some(semi_rel) = after_amp.find(';') else {
            return Err(ViesError::MalformedResponse(
                "unterminated XML entity reference".to_owned(),
            ));
        };
        let entity = &after_amp[..semi_rel];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                let code = u32::from_str_radix(&entity[2..], 16).map_err(|_| {
                    ViesError::MalformedResponse("invalid hex XML character reference".to_owned())
                })?;
                if code == 0 {
                    return Err(ViesError::MalformedResponse(
                        "NUL XML character reference is forbidden".to_owned(),
                    ));
                }
                let ch = char::from_u32(code).ok_or_else(|| {
                    ViesError::MalformedResponse("invalid Unicode scalar in XML reference".to_owned())
                })?;
                out.push(ch);
            }
            _ if entity.starts_with('#') => {
                let code = entity[1..].parse::<u32>().map_err(|_| {
                    ViesError::MalformedResponse("invalid decimal XML character reference".to_owned())
                })?;
                if code == 0 {
                    return Err(ViesError::MalformedResponse(
                        "NUL XML character reference is forbidden".to_owned(),
                    ));
                }
                let ch = char::from_u32(code).ok_or_else(|| {
                    ViesError::MalformedResponse("invalid Unicode scalar in XML reference".to_owned())
                })?;
                out.push(ch);
            }
            _ => {
                return Err(ViesError::MalformedResponse(format!(
                    "unsupported XML entity &{entity};"
                )));
            }
        }
        pos += amp_rel + 1 + semi_rel + 1;
    }
    Ok(out)
}

/// Builder for [`HttpViesClient`].
#[derive(Debug, Clone)]
pub struct HttpViesClientBuilder {
    endpoint: String,
    timeout: Duration,
    connect_timeout: Duration,
    max_response_bytes: usize,
    allow_insecure_http: bool,
}

impl Default for HttpViesClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpViesClientBuilder {
    /// Creates a builder with default EC VIES settings (10s timeout, 64 KiB cap, HTTPS only).
    #[must_use]
    pub fn new() -> Self {
        Self {
            endpoint: DEFAULT_VIES_ENDPOINT.to_owned(),
            timeout: DEFAULT_VIES_TIMEOUT,
            connect_timeout: DEFAULT_VIES_TIMEOUT,
            max_response_bytes: DEFAULT_VIES_MAX_RESPONSE_BYTES,
            allow_insecure_http: false,
        }
    }

    /// Overrides the VIES SOAP endpoint URL.
    #[must_use]
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    /// Sets the total request timeout (default 10 seconds).
    ///
    /// PHP equivalent: `new Vies\Client($timeout)`.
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

    /// Sets the maximum accepted response body size in bytes (default 64 KiB).
    #[must_use]
    pub const fn max_response_bytes(mut self, limit: usize) -> Self {
        self.max_response_bytes = limit;
        self
    }

    /// Allows plain `http://` endpoints (intended only for local mock servers in tests).
    #[must_use]
    pub const fn allow_insecure_http(mut self, allow: bool) -> Self {
        self.allow_insecure_http = allow;
        self
    }

    /// Validates configuration and constructs an [`HttpViesClient`].
    ///
    /// # Errors
    ///
    /// Returns [`ViesError::InvalidConfig`] if the URL is invalid, non-HTTPS without opt-in,
    /// timeout is zero, or `max_response_bytes` is zero.
    pub fn build(self) -> Result<HttpViesClient, ViesError> {
        if self.timeout.is_zero() || self.connect_timeout.is_zero() {
            return Err(ViesError::InvalidConfig(
                "VIES timeout must be greater than zero".to_owned(),
            ));
        }
        if self.max_response_bytes == 0 {
            return Err(ViesError::InvalidConfig(
                "VIES max_response_bytes must be greater than zero".to_owned(),
            ));
        }

        let parsed = Url::parse(&self.endpoint)
            .map_err(|err| ViesError::InvalidConfig(format!("invalid VIES endpoint URL: {err}")))?;
        match parsed.scheme() {
            "https" => {}
            "http" if self.allow_insecure_http => {}
            other => {
                return Err(ViesError::InvalidConfig(format!(
                    "VIES endpoint must use https (got {other})"
                )));
            }
        }

        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(self.connect_timeout)
            .timeout(self.timeout)
            .build()
            .map_err(|err| ViesError::InvalidConfig(format!("failed to build HTTP client: {err}")))?;

        Ok(HttpViesClient {
            http,
            endpoint: parsed,
            timeout: self.timeout,
            max_response_bytes: self.max_response_bytes,
        })
    }
}

/// HTTPS SOAP 1.1 client for the European Commission VIES service.
///
/// Posts a static SOAP 1.1 envelope directly to the VIES endpoint (no runtime WSDL fetch),
/// disables redirects, bounds response sizes and timeouts, and parses XML without external entities.
///
/// PHP equivalent: `Ibericode\Vat\Vies\Client`.
#[derive(Debug, Clone)]
pub struct HttpViesClient {
    http: reqwest::Client,
    endpoint: Url,
    timeout: Duration,
    max_response_bytes: usize,
}

impl HttpViesClient {
    /// Returns a builder for configuring [`HttpViesClient`].
    #[must_use]
    pub fn builder() -> HttpViesClientBuilder {
        HttpViesClientBuilder::new()
    }

    /// Returns the configured request timeout.
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Returns the configured maximum response size in bytes.
    #[must_use]
    pub const fn max_response_bytes(&self) -> usize {
        self.max_response_bytes
    }

    /// Returns the configured endpoint URL string.
    #[must_use]
    pub fn endpoint(&self) -> &str {
        self.endpoint.as_str()
    }
}

impl ViesClient for HttpViesClient {
    fn get_info<'a>(
        &'a self,
        country_code: &'a str,
        vat_number: &'a str,
    ) -> BoxFuture<'a, Result<ViesResponse, ViesError>> {
        Box::pin(async move {
            let envelope = build_check_vat_soap_envelope(country_code, vat_number)?;
            let response = self
                .http
                .post(self.endpoint.clone())
                .header(reqwest::header::CONTENT_TYPE, "text/xml; charset=utf-8")
                .header("SOAPAction", "\"\"")
                .body(envelope)
                .send()
                .await
                .map_err(|err| {
                    if err.is_timeout() {
                        ViesError::Timeout
                    } else {
                        ViesError::Http {
                            status: err.status().map(|s| s.as_u16()),
                            message: "failed to reach VIES service".to_owned(),
                        }
                    }
                })?;

            let status = response.status();
            let body = read_bounded_vies_body(response, self.max_response_bytes).await?;

            if status.is_success() {
                return parse_check_vat_soap_response_with_limit(&body, self.max_response_bytes);
            }

            // SOAP 1.1 delivers Fault responses with HTTP 500; classify any valid SOAP Fault first.
            match parse_check_vat_soap_response_with_limit(&body, self.max_response_bytes) {
                Err(err @ (ViesError::ServiceUnavailable { .. } | ViesError::Fault { .. })) => Err(err),
                _ => {
                    let code = status.as_u16();
                    if matches!(code, 429 | 502 | 503 | 504) {
                        Err(ViesError::ServiceUnavailable {
                            code: Some(code.to_string()),
                            message: format!("VIES returned HTTP {code}"),
                        })
                    } else {
                        Err(ViesError::Http {
                            status: Some(code),
                            message: format!("VIES returned unexpected HTTP {code}"),
                        })
                    }
                }
            }
        })
    }
}

async fn read_bounded_vies_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, ViesError> {
    if let Some(len) = response.content_length()
        && len > limit as u64
    {
        return Err(ViesError::ResponseTooLarge { limit });
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        if err.is_timeout() {
            ViesError::Timeout
        } else {
            ViesError::Http {
                status: None,
                message: "error reading VIES response body".to_owned(),
            }
        }
    })? {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(ViesError::ResponseTooLarge { limit });
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Canned reply for [`MockViesClient`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum MockViesReply {
    /// Returns a structured [`ViesResponse`].
    Response(ViesResponse),
    /// Parses raw SOAP XML bytes through [`parse_check_vat_soap_response`].
    RawXml(Vec<u8>),
    /// Returns a transient [`ViesError::ServiceUnavailable`] error.
    Unavailable(String),
    /// Returns a definitive [`ViesError::Fault`] error.
    Fault(String),
    /// Returns [`ViesError::Timeout`].
    Timeout,
}

#[derive(Debug)]
struct MockState {
    default_reply: MockViesReply,
    queue: VecDeque<MockViesReply>,
    calls: Vec<(String, String)>,
}

/// Deterministic mock [`ViesClient`] for unit and integration tests without live network I/O.
#[derive(Debug, Clone)]
pub struct MockViesClient {
    state: Arc<Mutex<MockState>>,
}

impl MockViesClient {
    /// Creates a mock client that returns `valid: true` for any lookup.
    #[must_use]
    pub fn always_valid() -> Self {
        Self::with_default(MockViesReply::Response(ViesResponse::new("", "", true)))
    }

    /// Creates a mock client that returns `valid: false` for any lookup.
    #[must_use]
    pub fn always_invalid() -> Self {
        Self::with_default(MockViesReply::Response(ViesResponse::new("", "", false)))
    }

    /// Creates a mock client with a custom default [`MockViesReply`].
    #[must_use]
    pub fn with_default(default_reply: MockViesReply) -> Self {
        Self {
            state: Arc::new(Mutex::new(MockState {
                default_reply,
                queue: VecDeque::new(),
                calls: Vec::new(),
            })),
        }
    }

    /// Queues a reply to be returned on the next call in FIFO order.
    pub fn push_reply(&self, reply: MockViesReply) {
        if let Ok(mut guard) = self.state.lock() {
            guard.queue.push_back(reply);
        }
    }

    /// Returns all `(country_code, vat_number)` calls recorded so far.
    #[must_use]
    pub fn calls(&self) -> Vec<(String, String)> {
        self.state
            .lock()
            .map(|guard| guard.calls.clone())
            .unwrap_or_default()
    }
}

impl ViesClient for MockViesClient {
    fn get_info<'a>(
        &'a self,
        country_code: &'a str,
        vat_number: &'a str,
    ) -> BoxFuture<'a, Result<ViesResponse, ViesError>> {
        let country = country_code.to_owned();
        let number = vat_number.to_owned();
        Box::pin(async move {
            let reply = {
                let mut guard = self
                    .state
                    .lock()
                    .map_err(|_| ViesError::MalformedResponse("mock state poisoned".to_owned()))?;
                guard.calls.push((country.clone(), number.clone()));
                guard
                    .queue
                    .pop_front()
                    .unwrap_or_else(|| guard.default_reply.clone())
            };

            match reply {
                MockViesReply::Response(mut resp) => {
                    if resp.country_code.is_empty() {
                        resp.country_code = country;
                    }
                    if resp.vat_number.is_empty() {
                        resp.vat_number = number;
                    }
                    Ok(resp)
                }
                MockViesReply::RawXml(bytes) => parse_check_vat_soap_response(&bytes),
                MockViesReply::Unavailable(msg) => Err(ViesError::ServiceUnavailable {
                    code: Some("Server".to_owned()),
                    message: msg,
                }),
                MockViesReply::Fault(msg) => Err(ViesError::Fault {
                    code: Some("Server".to_owned()),
                    message: msg,
                }),
                MockViesReply::Timeout => Err(ViesError::Timeout),
            }
        })
    }
}
