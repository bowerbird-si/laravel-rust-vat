//! European Commission VIES SOAP client, namespace-aware XML parser, and mock client.
//!
//! PHP equivalents: `Ibericode\Vat\Vies\Client`, `Ibericode\Vat\Vies\ViesException`, and
//! `Ibericode\Vat\Vies\ViesServiceUnavailableException`.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use roxmltree::{Document, Node, ParsingOptions};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::ViesError;
use crate::error::sanitize_error_detail;

/// Default EC VIES SOAP 1.1 endpoint URL.
pub const DEFAULT_VIES_ENDPOINT: &str = "https://ec.europa.eu/taxation_customs/vies/services/checkVatService";

/// Default VIES request timeout (10 seconds, matching PHP `Vies\Client::__construct(int $timeout = 10)`).
pub const DEFAULT_VIES_TIMEOUT: Duration = Duration::from_secs(10);

/// Default VIES response size cap (64 KiB).
pub const DEFAULT_VIES_MAX_RESPONSE_BYTES: usize = 64 * 1024;

/// SOAP 1.1 envelope namespace URI.
const SOAP_1_1_NS: &str = "http://schemas.xmlsoap.org/soap/envelope/";

/// SOAP 1.2 envelope namespace URI.
const SOAP_1_2_NS: &str = "http://www.w3.org/2003/05/soap-envelope";

/// EC VIES `checkVat` XML types namespace URI.
const VIES_TYPES_NS: &str = "urn:ec.europa.eu:taxud:vies:services:checkVat:types";

/// Maximum XML element nesting depth allowed when parsing VIES SOAP responses.
const MAX_XML_DEPTH: usize = 32;

/// Maximum number of XML nodes allowed when parsing VIES SOAP responses.
const MAX_XML_NODES: u32 = 512;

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

/// Normalizes a VAT number body for identity comparison (ASCII uppercase, spaces removed).
fn normalize_vat_part(value: &str) -> String {
    value
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .map(|b| b.to_ascii_uppercase() as char)
        .collect()
}

/// Verifies that the `(country_code, vat_number)` returned in a [`ViesResponse`] matches the
/// requested VAT identity.
///
/// Prevents a misrouted or replayed positive VIES reply for trader A from passing verification
/// for trader B.
///
/// # Errors
///
/// Returns [`ViesError::MalformedResponse`] if the returned identity is empty or does not match.
pub fn verify_vies_response_identity(
    requested_country: &str,
    requested_number: &str,
    response: &ViesResponse,
) -> Result<(), ViesError> {
    let req_cc = requested_country.trim().to_ascii_uppercase();
    let resp_cc = response.country_code.trim().to_ascii_uppercase();
    let req_num = normalize_vat_part(requested_number);
    let resp_num = normalize_vat_part(&response.vat_number);

    if resp_cc.is_empty() || resp_num.is_empty() || resp_cc != req_cc || resp_num != req_num {
        return Err(ViesError::MalformedResponse(
            "VIES response VAT identity does not match request".to_owned(),
        ));
    }
    Ok(())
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
            verify_vies_response_identity(country_code, vat_number, &info)?;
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

/// Parses a VIES SOAP XML response or fault using a namespace-aware XML 1.0 parser with DTD
/// support disabled.
///
/// Enforces:
/// - Response byte cap (`DEFAULT_VIES_MAX_RESPONSE_BYTES`) and valid UTF-8
/// - Rejection of `<!DOCTYPE` / `<!ENTITY` / DTD declarations
/// - SOAP 1.1 or SOAP 1.2 `Envelope` namespace, optional single leading `Header` (rejecting
///   unsupported `mustUnderstand` blocks), and a single `Body` child in that namespace
/// - Either a single SOAP `Fault` or a single `checkVatResponse` in the EC VIES namespace
/// - Namespace-qualified (`urn:ec.europa.eu:taxud:vies:services:checkVat:types`) text-only
///   `<countryCode>`, `<vatNumber>`, and `<valid>` elements (no child elements inside leaf fields),
///   with `<valid>` matching `xsd:boolean` (`"true"`, `"false"`, `"1"`, or `"0"`) under XML Schema
///   whitespace rules (`0x20`, `0x09`, `0x0A`, `0x0D`)
///
/// # Errors
///
/// - [`ViesError::ResponseTooLarge`] if `xml.len() > DEFAULT_VIES_MAX_RESPONSE_BYTES`
/// - [`ViesError::ServiceUnavailable`] for SOAP faults matching [`is_transient_fault`]
/// - [`ViesError::Fault`] for definitive SOAP faults
/// - [`ViesError::MalformedResponse`] for invalid XML, wrong namespaces, DTD/XXE, or missing fields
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

    let upper = text.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE")
        || upper.contains("<!ENTITY")
        || upper.contains("<!ATTLIST")
        || upper.contains("<!ELEMENT")
    {
        return Err(ViesError::MalformedResponse(
            "XML DTD and entity declarations are forbidden".to_owned(),
        ));
    }

    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XML_NODES,
            entity_resolver: None,
        },
    )
    .map_err(|_| ViesError::MalformedResponse("invalid XML document".to_owned()))?;

    let root = doc.root_element();
    enforce_max_depth(root, 1)?;

    let soap_ns = match (root.tag_name().namespace(), root.tag_name().name()) {
        (Some(SOAP_1_1_NS), "Envelope") => SOAP_1_1_NS,
        (Some(SOAP_1_2_NS), "Envelope") => SOAP_1_2_NS,
        _ => {
            return Err(ViesError::MalformedResponse(
                "XML root element is not a SOAP 1.1 or 1.2 Envelope".to_owned(),
            ));
        }
    };

    let mut seen_header = false;
    let mut body_node: Option<Node<'_, '_>> = None;
    for child in root.children().filter(Node::is_element) {
        match (child.tag_name().namespace(), child.tag_name().name()) {
            (Some(ns), "Header") if ns == soap_ns => {
                if seen_header || body_node.is_some() {
                    return Err(ViesError::MalformedResponse(
                        "SOAP Envelope may contain at most one Header before Body".to_owned(),
                    ));
                }
                validate_soap_header(child, soap_ns)?;
                seen_header = true;
            }
            (Some(ns), "Body") if ns == soap_ns => {
                if body_node.is_some() {
                    return Err(ViesError::MalformedResponse(
                        "SOAP Envelope contains multiple Body elements".to_owned(),
                    ));
                }
                body_node = Some(child);
            }
            _ => {
                return Err(ViesError::MalformedResponse(
                    "unexpected element directly inside SOAP Envelope".to_owned(),
                ));
            }
        }
    }

    let body =
        body_node.ok_or_else(|| ViesError::MalformedResponse("SOAP Envelope is missing Body".to_owned()))?;

    let body_elements: Vec<Node<'_, '_>> = body.children().filter(Node::is_element).collect();
    if body_elements.len() != 1 {
        return Err(ViesError::MalformedResponse(
            "SOAP Body must contain exactly one element".to_owned(),
        ));
    }

    let payload = body_elements[0];
    match (payload.tag_name().namespace(), payload.tag_name().name()) {
        (Some(ns), "Fault") if ns == soap_ns => Err(parse_soap_fault(payload, soap_ns)),
        (Some(VIES_TYPES_NS), "checkVatResponse") => parse_check_vat_response_node(payload),
        _ => Err(ViesError::MalformedResponse(
            "SOAP Body contains neither a SOAP Fault nor a VIES checkVatResponse".to_owned(),
        )),
    }
}

fn enforce_max_depth(node: Node<'_, '_>, depth: usize) -> Result<(), ViesError> {
    if depth > MAX_XML_DEPTH {
        return Err(ViesError::MalformedResponse(
            "XML nesting depth exceeded safety limit".to_owned(),
        ));
    }
    for child in node.children().filter(Node::is_element) {
        enforce_max_depth(child, depth + 1)?;
    }
    Ok(())
}

/// Reads leaf text content strictly: rejects any nested child elements or processing instructions,
/// and rejects comments splitting character data inside scalar fields like `<valid>`.
fn read_strict_scalar_text(node: Node<'_, '_>, allow_comments: bool) -> Result<String, ViesError> {
    let mut text = String::new();
    for child in node.children() {
        if child.is_text() {
            if let Some(t) = child.text() {
                text.push_str(t);
            }
        } else if child.is_comment() && allow_comments {
            continue;
        } else {
            return Err(ViesError::MalformedResponse(format!(
                "unexpected non-text child inside <{}>",
                node.tag_name().name()
            )));
        }
    }
    Ok(text)
}

/// Trims only XML 1.0 / XML Schema whitespace characters (`#x20`, `#x9`, `#xD`, `#xA`).
fn trim_xml_whitespace(input: &str) -> &str {
    input.trim_matches(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n'))
}

/// Validates a SOAP `Header`: rejects any header block carrying `mustUnderstand="1"` or `"true"`
/// addressed to this recipient, since this client implements no SOAP header extensions.
fn validate_soap_header(header: Node<'_, '_>, soap_ns: &str) -> Result<(), ViesError> {
    const SOAP_1_2_ROLE_NONE: &str = "http://www.w3.org/2003/05/soap-envelope/role/none";

    for block in header.children().filter(Node::is_element) {
        if let Some(must_understand) = block.attribute((soap_ns, "mustUnderstand")) {
            let mandatory = match trim_xml_whitespace(must_understand) {
                "1" | "true" => true,
                "0" | "false" => false,
                _ => {
                    return Err(ViesError::MalformedResponse(
                        "invalid SOAP mustUnderstand attribute value".to_owned(),
                    ));
                }
            };
            if mandatory {
                let role_is_none = soap_ns == SOAP_1_2_NS
                    && block.attribute((SOAP_1_2_NS, "role")).map(trim_xml_whitespace)
                        == Some(SOAP_1_2_ROLE_NONE);
                if !role_is_none {
                    return Err(ViesError::MalformedResponse(
                        "unsupported mandatory SOAP header block".to_owned(),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn parse_check_vat_response_node(node: Node<'_, '_>) -> Result<ViesResponse, ViesError> {
    let mut country_code: Option<String> = None;
    let mut vat_number: Option<String> = None;
    let mut request_date: Option<String> = None;
    let mut valid_raw: Option<String> = None;
    let mut name: Option<String> = None;
    let mut address: Option<String> = None;

    for child in node.children().filter(Node::is_element) {
        // Per the EC VIES WSDL (`elementFormDefault="qualified"`), all checkVatResponse
        // fields must be qualified in `VIES_TYPES_NS`.
        if child.tag_name().namespace() != Some(VIES_TYPES_NS) {
            return Err(ViesError::MalformedResponse(
                "checkVatResponse child element must be in the EC VIES namespace".to_owned(),
            ));
        }

        match child.tag_name().name() {
            "countryCode" => {
                if country_code.is_some() {
                    return Err(ViesError::MalformedResponse(
                        "duplicate countryCode element".to_owned(),
                    ));
                }
                country_code = Some(trim_xml_whitespace(&read_strict_scalar_text(child, false)?).to_owned());
            }
            "vatNumber" => {
                if vat_number.is_some() {
                    return Err(ViesError::MalformedResponse(
                        "duplicate vatNumber element".to_owned(),
                    ));
                }
                vat_number = Some(trim_xml_whitespace(&read_strict_scalar_text(child, false)?).to_owned());
            }
            "requestDate" => {
                if request_date.is_some() {
                    return Err(ViesError::MalformedResponse(
                        "duplicate requestDate element".to_owned(),
                    ));
                }
                let val = trim_xml_whitespace(&read_strict_scalar_text(child, false)?).to_owned();
                request_date = if val.is_empty() { None } else { Some(val) };
            }
            "valid" => {
                if valid_raw.is_some() {
                    return Err(ViesError::MalformedResponse("duplicate valid element".to_owned()));
                }
                valid_raw = Some(read_strict_scalar_text(child, false)?);
            }
            "name" => {
                if name.is_some() {
                    return Err(ViesError::MalformedResponse("duplicate name element".to_owned()));
                }
                let val = read_strict_scalar_text(child, true)?;
                name = if val.is_empty() { None } else { Some(val) };
            }
            "address" => {
                if address.is_some() {
                    return Err(ViesError::MalformedResponse(
                        "duplicate address element".to_owned(),
                    ));
                }
                let val = read_strict_scalar_text(child, true)?;
                address = if val.is_empty() { None } else { Some(val) };
            }
            _ => {
                // Ignore unknown optional VIES extension fields in VIES_TYPES_NS.
            }
        }
    }

    let valid = match valid_raw.as_deref().map(trim_xml_whitespace) {
        Some("true" | "1") => true,
        Some("false" | "0") => false,
        Some(_) => {
            return Err(ViesError::MalformedResponse(
                "VIES \"valid\" field must be an xsd:boolean (\"true\", \"false\", \"1\", or \"0\")"
                    .to_owned(),
            ));
        }
        None => {
            return Err(ViesError::MalformedResponse(
                "VIES response is missing the \"valid\" field".to_owned(),
            ));
        }
    };

    let country_code = country_code
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ViesError::MalformedResponse("VIES response is missing \"countryCode\"".to_owned()))?;
    let vat_number = vat_number
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ViesError::MalformedResponse("VIES response is missing \"vatNumber\"".to_owned()))?;

    Ok(ViesResponse {
        country_code,
        vat_number,
        request_date,
        valid,
        name,
        address,
    })
}

fn parse_soap_fault(fault_node: Node<'_, '_>, soap_ns: &str) -> ViesError {
    let mut fault_code: Option<String> = None;
    let mut fault_string: Option<String> = None;

    if soap_ns == SOAP_1_1_NS {
        for child in fault_node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "faultcode" if fault_code.is_none() => {
                    if let Ok(text) = read_strict_scalar_text(child, true) {
                        let clean = sanitize_error_detail(&text);
                        if !clean.is_empty() {
                            fault_code = Some(clean);
                        }
                    }
                }
                "faultstring" if fault_string.is_none() => {
                    if let Ok(text) = read_strict_scalar_text(child, true) {
                        let clean = sanitize_error_detail(&text);
                        if !clean.is_empty() {
                            fault_string = Some(clean);
                        }
                    }
                }
                _ => {}
            }
        }
    } else {
        for child in fault_node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "Code" if fault_code.is_none() => {
                    if let Some(val) = child
                        .children()
                        .find(|n| n.is_element() && n.tag_name().name() == "Value")
                        && let Ok(text) = read_strict_scalar_text(val, true)
                    {
                        let clean = sanitize_error_detail(&text);
                        if !clean.is_empty() {
                            fault_code = Some(clean);
                        }
                    }
                }
                "Reason" if fault_string.is_none() => {
                    if let Some(val) = child
                        .children()
                        .find(|n| n.is_element() && n.tag_name().name() == "Text")
                        && let Ok(text) = read_strict_scalar_text(val, true)
                    {
                        let clean = sanitize_error_detail(&text);
                        if !clean.is_empty() {
                            fault_string = Some(clean);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let message = fault_string
        .or_else(|| fault_code.clone())
        .unwrap_or_else(|| "VIES SOAP fault".to_owned());

    if is_transient_fault(&message) || fault_code.as_deref().is_some_and(is_transient_fault) {
        ViesError::ServiceUnavailable {
            code: fault_code,
            message,
        }
    } else {
        ViesError::Fault {
            code: fault_code,
            message,
        }
    }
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
/// disables redirects, bounds response sizes and timeouts, parses XML with DTD disabled, and
/// verifies that the returned VAT identity matches the request.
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
                let parsed = parse_check_vat_soap_response_with_limit(&body, self.max_response_bytes)?;
                verify_vies_response_identity(country_code, vat_number, &parsed)?;
                return Ok(parsed);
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
                        resp.country_code = country.clone();
                    }
                    if resp.vat_number.is_empty() {
                        resp.vat_number = number.clone();
                    }
                    verify_vies_response_identity(&country, &number, &resp)?;
                    Ok(resp)
                }
                MockViesReply::RawXml(bytes) => {
                    let parsed = parse_check_vat_soap_response(&bytes)?;
                    verify_vies_response_identity(&country, &number, &parsed)?;
                    Ok(parsed)
                }
                MockViesReply::Unavailable(msg) => Err(ViesError::ServiceUnavailable {
                    code: Some("Server".to_owned()),
                    message: sanitize_error_detail(&msg),
                }),
                MockViesReply::Fault(msg) => Err(ViesError::Fault {
                    code: Some("Server".to_owned()),
                    message: sanitize_error_detail(&msg),
                }),
                MockViesReply::Timeout => Err(ViesError::Timeout),
            }
        })
    }
}
