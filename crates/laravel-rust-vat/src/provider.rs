//! Service provider for `laravel-rust-vat`.

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::{VatConfig, VatService};

/// Registers [`VatConfig`] and the [`VatService`] singleton in a Laravel for Rust application.
///
/// ```
/// use laravel::Application;
/// use laravel_rust_vat::VatServiceProvider;
///
/// let _builder = Application::configure().with_providers(|providers| {
///     providers.add(VatServiceProvider::new());
/// });
/// ```
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct VatServiceProvider;

impl VatServiceProvider {
    /// Creates the service provider.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl ServiceProvider for VatServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(|app: Container| async move {
            let config = app.config().section::<VatConfig>().clone();
            VatService::new(config).map_err(|err| laravel::abort_with(500, err.to_string()))
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config().section::<VatConfig>();
        config
            .validate()
            .map_err(|err| laravel::abort_with(500, err.to_string()))?;
        app.resolve::<VatService>().await?;
        Ok(())
    }
}
