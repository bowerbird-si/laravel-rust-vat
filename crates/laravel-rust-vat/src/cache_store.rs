//! Laravel cache-backed [`RatesStore`] implementation.

use std::time::Duration;

use jiff::Timestamp;
use laravel::cache::{self, Repository};
use laravel_rust_vat_core::{BoxFuture, CachedRates, RatesStore, RatesTable, VatError};

use crate::config::{DEFAULT_RATES_CACHE_KEY, DEFAULT_RATES_STALE_TTL};

/// Stores EU VAT rates in a Laravel for Rust cache [`Repository`].
///
/// Persists [`CachedRates`] (both the rate table and its `fetched_at` timestamp) under a single
/// cache key with TTL `stale_ttl`. Keeping `stale_ttl` longer than `refresh_interval` preserves
/// stale-cache fallback if the remote rates endpoint is temporarily unavailable.
#[derive(Clone)]
pub struct CacheRatesStore {
    target: CacheTarget,
    key: String,
    stale_ttl: Duration,
}

#[derive(Clone)]
enum CacheTarget {
    /// Uses a specific [`Repository`] instance directly (for standalone use or tests).
    Repository(Repository),
    /// Resolves a named Laravel cache store (or the default store when `None`) from the active app.
    Named(Option<String>),
}

impl std::fmt::Debug for CacheRatesStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CacheRatesStore")
            .field("key", &self.key)
            .field("stale_ttl", &self.stale_ttl)
            .finish_non_exhaustive()
    }
}

impl CacheRatesStore {
    /// Creates a store backed by the application's default Laravel cache store.
    #[must_use]
    pub fn default_store() -> Self {
        Self {
            target: CacheTarget::Named(None),
            key: DEFAULT_RATES_CACHE_KEY.to_owned(),
            stale_ttl: DEFAULT_RATES_STALE_TTL,
        }
    }

    /// Creates a store backed by a named Laravel cache store (or default when `store` is `None`).
    #[must_use]
    pub fn named(store: Option<String>, key: impl Into<String>, stale_ttl: Duration) -> Self {
        Self {
            target: CacheTarget::Named(store),
            key: key.into(),
            stale_ttl,
        }
    }

    /// Creates a store backed directly by a Laravel cache [`Repository`].
    #[must_use]
    pub fn with_repository(repository: Repository, key: impl Into<String>, stale_ttl: Duration) -> Self {
        Self {
            target: CacheTarget::Repository(repository),
            key: key.into(),
            stale_ttl,
        }
    }

    /// Returns the configured cache key.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Returns the configured stale-cache retention TTL.
    #[must_use]
    pub const fn stale_ttl(&self) -> Duration {
        self.stale_ttl
    }

    fn resolve_repository(&self) -> Result<Repository, VatError> {
        match &self.target {
            CacheTarget::Repository(repo) => Ok(repo.clone()),
            CacheTarget::Named(Some(name)) => cache::store(name.as_str())
                .map_err(|err| VatError::Cache(format!("failed to resolve cache store: {err}"))),
            CacheTarget::Named(None) => cache::manager()
                .default_store()
                .map_err(|err| VatError::Cache(format!("failed to resolve default cache store: {err}"))),
        }
    }
}

impl RatesStore for CacheRatesStore {
    fn load(&self) -> BoxFuture<'_, Result<Option<CachedRates>, VatError>> {
        Box::pin(async move {
            let repo = self.resolve_repository()?;
            match repo.get::<CachedRates>(&self.key).await {
                Ok(entry) => Ok(entry),
                Err(err) => {
                    tracing::warn!(
                        key = %self.key,
                        error = %err,
                        "vat: unreadable cached rates entry; treating as cache miss"
                    );
                    Ok(None)
                }
            }
        })
    }

    fn save<'a>(
        &'a self,
        table: &'a RatesTable,
        fetched_at: Timestamp,
    ) -> BoxFuture<'a, Result<(), VatError>> {
        let entry = CachedRates::new(table.clone(), fetched_at);
        let ttl = jiff::SignedDuration::try_from(self.stale_ttl)
            .unwrap_or_else(|_| jiff::SignedDuration::from_hours(24 * 7));
        Box::pin(async move {
            let repo = self.resolve_repository()?;
            repo.put(&self.key, &entry, ttl)
                .await
                .map_err(|err| VatError::Cache(format!("failed to write rates cache: {err}")))
        })
    }
}
