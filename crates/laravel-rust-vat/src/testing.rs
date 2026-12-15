//! Per-application testing fake for [`VatService`](crate::VatService) and [`VatRule`](crate::VatRule).
//!
//! Can only be installed when `APP_ENV=testing`. Never contacts live VIES or remote rates endpoints.

use std::collections::VecDeque;

use laravel_rust_vat_core::{RatesTable, ViesError, ViesResponse};

use crate::service::VatService;

/// Canned VIES outcome returned by [`VatFake`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum FakeViesOutcome {
    /// VIES confirmed the VAT number is valid.
    Valid,
    /// VIES confirmed the VAT number is invalid.
    Invalid,
    /// VIES returned a full synthetic [`ViesResponse`].
    Response(ViesResponse),
    /// VIES returned a transient unavailability fault (`MS_UNAVAILABLE`, etc.).
    ServiceUnavailable(String),
    /// VIES returned a definitive fault (`INVALID_INPUT`, etc.).
    Fault(String),
    /// VIES request timed out.
    Timeout,
}

impl FakeViesOutcome {
    pub(crate) fn into_result(self, country_code: &str, vat_number: &str) -> Result<ViesResponse, ViesError> {
        match self {
            Self::Valid => Ok(ViesResponse::new(country_code, vat_number, true)),
            Self::Invalid => Ok(ViesResponse::new(country_code, vat_number, false)),
            Self::Response(resp) => Ok(resp),
            Self::ServiceUnavailable(message) => Err(ViesError::ServiceUnavailable {
                code: Some("Server".to_owned()),
                message,
            }),
            Self::Fault(message) => Err(ViesError::Fault {
                code: Some("Server".to_owned()),
                message,
            }),
            Self::Timeout => Err(ViesError::Timeout),
        }
    }
}

#[derive(Debug)]
pub(crate) struct FakeState {
    pub(crate) generation: u64,
    pub(crate) default_vies: FakeViesOutcome,
    pub(crate) vies_queue: VecDeque<FakeViesOutcome>,
    pub(crate) vies_calls: Vec<(String, String)>,
    pub(crate) rates_table: Option<RatesTable>,
}

impl FakeState {
    pub(crate) fn new(generation: u64) -> Self {
        Self {
            generation,
            default_vies: FakeViesOutcome::Valid,
            vies_queue: VecDeque::new(),
            vies_calls: Vec::new(),
            rates_table: None,
        }
    }
}

/// Handle for configuring and asserting fake VAT behaviour inside an `APP_ENV=testing` app.
#[derive(Clone)]
pub struct VatFake {
    service: VatService,
    generation: u64,
}

impl std::fmt::Debug for VatFake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VatFake")
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl VatFake {
    pub(crate) const fn new(service: VatService, generation: u64) -> Self {
        Self { service, generation }
    }

    /// Sets the default VIES outcome to valid.
    pub fn vies_valid(&self) -> &Self {
        self.service
            .with_fake_mut(self.generation, |s| s.default_vies = FakeViesOutcome::Valid);
        self
    }

    /// Sets the default VIES outcome to invalid.
    pub fn vies_invalid(&self) -> &Self {
        self.service
            .with_fake_mut(self.generation, |s| s.default_vies = FakeViesOutcome::Invalid);
        self
    }

    /// Sets the default VIES outcome to transient unavailability (for example `"MS_UNAVAILABLE"`).
    pub fn vies_unavailable(&self, reason: impl Into<String>) -> &Self {
        let reason = reason.into();
        self.service.with_fake_mut(self.generation, |s| {
            s.default_vies = FakeViesOutcome::ServiceUnavailable(reason);
        });
        self
    }

    /// Queues a single VIES outcome to be consumed in FIFO order.
    pub fn push_vies(&self, outcome: FakeViesOutcome) -> &Self {
        self.service
            .with_fake_mut(self.generation, |s| s.vies_queue.push_back(outcome));
        self
    }

    /// Supplies a static [`RatesTable`] returned by `VatService` rate lookups without HTTP I/O.
    pub fn with_rates(&self, table: RatesTable) -> &Self {
        self.service
            .with_fake_mut(self.generation, |s| s.rates_table = Some(table));
        self
    }

    /// Returns all `(country_code, vat_number)` VIES lookups recorded by this fake.
    #[must_use]
    pub fn vies_calls(&self) -> Vec<(String, String)> {
        self.service.fake_vies_calls(self.generation)
    }

    /// Asserts that VIES was called `expected` times.
    ///
    /// # Panics
    ///
    /// Panics if the recorded call count differs from `expected`.
    pub fn assert_vies_called_times(&self, expected: usize) {
        let actual = self.vies_calls().len();
        assert_eq!(
            actual, expected,
            "expected {expected} VIES lookup(s), observed {actual}"
        );
    }
}

/// Installs a [`VatFake`] on the current Laravel application's [`VatService`] singleton.
///
/// Refuses to install outside `APP_ENV=testing`.
///
/// # Errors
///
/// Returns an error if the application is not running in the `testing` environment or if
/// [`VatService`] is not registered.
pub async fn fake() -> laravel::Result<VatFake> {
    if !matches!(
        laravel::config().app.env,
        laravel::config::app::Environment::Testing
    ) {
        return Err(laravel::abort_with(
            500,
            "laravel_rust_vat::testing::fake() may only be used when APP_ENV=testing",
        ));
    }
    let service = (*laravel::resolve::<VatService>().await?).clone();
    Ok(service.install_fake())
}
