//! Laravel validation rule for EU VAT numbers.
//!
//! Modelled after `laravel-rust-iban::IbanRule` with optional VIES existence checks that fail
//! closed on errors or outages.

use std::sync::Arc;

use laravel::validation::{Field, Rule, RuleError, ValidationRule};
use laravel_rust_vat_core::{ViesClient, parse_vat_number};

use crate::config::DEFAULT_VALIDATION_MESSAGE;
use crate::service::VatService;

/// Fixed public HTTP 503 message returned when `abort_on_vies_error()` is enabled and VIES is
/// temporarily unavailable.
const PUBLIC_VIES_UNAVAILABLE_MESSAGE: &str = "VAT verification service is temporarily unavailable.";

/// Fixed public HTTP 502 message returned when `abort_on_vies_error()` is enabled and VIES fails
/// with a non-transient error.
const PUBLIC_VIES_ERROR_MESSAGE: &str = "VAT verification service returned an error.";

/// A Laravel validation rule for EU VAT numbers.
///
/// By default checks VAT number syntax locally against all 29 EU / VIES country formats
/// (`Validator::validateVatNumberFormat`). Call [`VatRule::check_existence`] to also verify
/// the number against the European Commission VIES service.
///
/// **Fail closed:** VIES outages, timeouts, faults, and malformed responses never pass validation.
/// Laravel treats `None`, `null`, and empty strings as absent and skips this rule; pair with
/// `Rule::required()` for mandatory fields.
///
/// ```
/// use laravel_rust_vat::VatRule;
///
/// let format_only = VatRule::new().countries(["NL", "DE"]);
/// let with_vies = VatRule::new().check_existence().message("Invalid :attribute.");
/// # let _ = (format_only, with_vies);
/// ```
#[derive(Clone)]
pub struct VatRule {
    check_existence: bool,
    countries: Option<Vec<String>>,
    message: Option<String>,
    abort_on_vies_error: bool,
    vies_client: Option<Arc<dyn ViesClient>>,
}

impl std::fmt::Debug for VatRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VatRule")
            .field("check_existence", &self.check_existence)
            .field("countries", &self.countries)
            .field("message", &self.message)
            .field("abort_on_vies_error", &self.abort_on_vies_error)
            .finish_non_exhaustive()
    }
}

impl Default for VatRule {
    fn default() -> Self {
        Self::new()
    }
}

impl VatRule {
    /// Creates a format-only EU VAT validation rule (no network calls).
    ///
    /// PHP equivalent: `Validator::validateVatNumberFormat()`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            check_existence: false,
            countries: None,
            message: None,
            abort_on_vies_error: false,
            vies_client: None,
        }
    }

    /// Enables VIES existence verification in addition to format validation.
    ///
    /// Uses the application's registered [`VatService`] singleton unless a custom client was
    /// provided via [`VatRule::with_vies_client`].
    ///
    /// PHP equivalent: `Validator::validateVatNumber()`.
    #[must_use]
    pub const fn check_existence(mut self) -> Self {
        self.check_existence = true;
        self
    }

    /// Supplies an explicit [`ViesClient`] for this rule and enables existence checking.
    #[must_use]
    pub fn with_vies_client(mut self, client: impl ViesClient + 'static) -> Self {
        self.check_existence = true;
        self.vies_client = Some(Arc::new(client));
        self
    }

    /// Restricts accepted VAT numbers to the given VAT prefixes (ASCII case-insensitive,
    /// for example `["NL", "DE", "EL", "XI"]`).
    #[must_use]
    pub fn countries(mut self, prefixes: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        self.countries = Some(
            prefixes
                .into_iter()
                .map(|p| p.as_ref().to_ascii_uppercase())
                .collect(),
        );
        self
    }

    /// Sets the Laravel validation error message template. The framework expands `:attribute`.
    #[must_use]
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Returns an HTTP 503/502 [`RuleError::Failed`] instead of a validation rejection when VIES
    /// is unavailable or errors out, allowing callers to distinguish outages from invalid numbers.
    ///
    /// Both modes fail closed: a VIES error never passes validation.
    #[must_use]
    pub const fn abort_on_vies_error(mut self) -> Self {
        self.abort_on_vies_error = true;
        self
    }

    fn matches_country_filter(&self, country_prefix: &str) -> bool {
        self.countries
            .as_ref()
            .is_none_or(|allowed| allowed.iter().any(|c| c == country_prefix))
    }
}

impl From<VatRule> for Rule {
    fn from(rule: VatRule) -> Self {
        Self::custom(rule)
    }
}

impl ValidationRule for VatRule {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(value) = field.value else {
            return Ok(());
        };
        if value.is_null() {
            return Ok(());
        }

        let fallback_message = self.message.as_deref().unwrap_or(DEFAULT_VALIDATION_MESSAGE);

        let Some(text) = value.as_str() else {
            return Err(field.reject(fallback_message));
        };
        if text.is_empty() {
            return Ok(());
        }

        let Some((country, number)) = parse_vat_number(text) else {
            return Err(field.reject(fallback_message));
        };
        if !self.matches_country_filter(&country) {
            return Err(field.reject(fallback_message));
        }

        if !self.check_existence {
            return Ok(());
        }

        // Resolve custom VIES client or application's registered VatService singleton.
        let (check_result, resolved_message) = if let Some(client) = &self.vies_client {
            (
                client.check_vat(&country, &number).await,
                fallback_message.to_owned(),
            )
        } else {
            let service = (*laravel::resolve::<VatService>().await?).clone();
            let msg = self
                .message
                .clone()
                .unwrap_or_else(|| service.config().validation_message.clone());
            (service.check_vies_parts(&country, &number).await, msg)
        };

        match check_result {
            Ok(true) => Ok(()),
            Ok(false) => Err(field.reject(resolved_message.as_str())),
            Err(err) => {
                let category = err.category();
                let unavailable = err.is_unavailable();
                tracing::warn!(
                    field = field.name,
                    category,
                    unavailable,
                    "vat: VIES verification failed; failing closed"
                );
                if self.abort_on_vies_error {
                    let (status, public_msg) = if unavailable {
                        (503, PUBLIC_VIES_UNAVAILABLE_MESSAGE)
                    } else {
                        (502, PUBLIC_VIES_ERROR_MESSAGE)
                    };
                    Err(RuleError::from(laravel::abort_with(status, public_msg)))
                } else {
                    Err(field.reject(resolved_message.as_str()))
                }
            }
        }
    }
}
