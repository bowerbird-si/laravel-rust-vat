//! Laravel cache-backed [`RatesStore`] implementation.

use std::time::Duration;

use jiff::Timestamp;
use laravel::cache::{self, Repository};
use laravel_rust_vat_core::{
    BoxFuture, CachedRates, DEFAULT_RATES_MAX_BYTES, RatesStore, RatesTable, VatError, validate_rates_table,
};

use crate::config::{DEFAULT_RATES_CACHE_KEY, DEFAULT_RATES_STALE_TTL};

/// Stores EU VAT rates in a Laravel for Rust cache [`Repository`].
///
/// Persists [`CachedRates`] as a JSON string under a single cache key with TTL `stale_ttl`.
/// On read, enforces `max_bytes` before JSON deserialization and runs [`validate_rates_table`]
/// (rejecting oversized payloads, malformed JSON, and negative, `> 100`, or non-finite rates as
/// cache misses).
///
/// # Trust boundary
///
/// `Repository::get::<String>` allocates the stored string from the underlying Laravel cache
/// backend before `max_bytes` can be checked. Deployments must use a trusted cache backend with
/// backend-level entry size limits (for example, Redis `proto-max-bulk-len` or store limits) to
/// cap worker memory allocation prior to retrieval.
#[derive(Clone)]
pub struct CacheRatesStore {
    target: CacheTarget,
    key: String,
    stale_ttl: Duration,
    max_bytes: usize,
}

#[derive(Clone)]
enum CacheTarget {
    Repository(Repository),
    Named(Option<String>),
}

impl std::fmt::Debug for CacheRatesStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CacheRatesStore")
            .field("key", &self.key)
            .field("stale_ttl", &self.stale_ttl)
            .field("max_bytes", &self.max_bytes)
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
            max_bytes: DEFAULT_RATES_MAX_BYTES,
        }
    }

    /// Creates a store backed by a named Laravel cache store (or default when `store` is `None`).
    #[must_use]
    pub fn named(store: Option<String>, key: impl Into<String>, stale_ttl: Duration) -> Self {
        Self {
            target: CacheTarget::Named(store),
            key: key.into(),
            stale_ttl,
            max_bytes: DEFAULT_RATES_MAX_BYTES,
        }
    }

    /// Creates a store backed directly by a Laravel cache [`Repository`].
    #[must_use]
    pub fn with_repository(repository: Repository, key: impl Into<String>, stale_ttl: Duration) -> Self {
        Self {
            target: CacheTarget::Repository(repository),
            key: key.into(),
            stale_ttl,
            max_bytes: DEFAULT_RATES_MAX_BYTES,
        }
    }

    /// Overrides the maximum accepted cached JSON payload size in bytes (default 2 MiB).
    #[must_use]
    pub const fn max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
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
            let raw: Option<String> = match repo.get::<String>(&self.key).await {
                Ok(entry) => entry,
                Err(_) => {
                    tracing::warn!(
                        key = %self.key,
                        "vat: unreadable cached rates entry; treating as cache miss"
                    );
                    return Ok(None);
                }
            };

            let Some(payload) = raw else {
                return Ok(None);
            };
            if payload.len() > self.max_bytes {
                tracing::warn!(
                    key = %self.key,
                    limit = self.max_bytes,
                    "vat: cached rates payload exceeded byte limit; treating as cache miss"
                );
                return Ok(None);
            }

            let Ok(entry) = serde_json::from_str::<CachedRates>(&payload) else {
                tracing::warn!(
                    key = %self.key,
                    "vat: corrupt cached rates JSON; treating as cache miss"
                );
                return Ok(None);
            };
            if validate_rates_table(&entry.table).is_err() {
                tracing::warn!(
                    key = %self.key,
                    "vat: cached rates failed semantic validation; treating as cache miss"
                );
                return Ok(None);
            }

            Ok(Some(entry))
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
            validate_rates_table(&entry.table)?;
            let payload = serde_json::to_string(&entry)
                .map_err(|err| VatError::Cache(format!("failed to serialize rates cache: {err}")))?;
            if payload.len() > self.max_bytes {
                return Err(VatError::Cache(format!(
                    "serialized rates cache exceeded maximum allowed size of {} bytes",
                    self.max_bytes
                )));
            }
            let repo = self.resolve_repository()?;
            repo.put(&self.key, &payload, ttl)
                .await
                .map_err(|err| VatError::Cache(format!("failed to write rates cache: {err}")))
        })
    }
}
