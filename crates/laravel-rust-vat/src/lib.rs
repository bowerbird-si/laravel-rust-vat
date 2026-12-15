//! Rust port of ibericode/vat: EU VAT number validation, VIES verification, EU VAT rates, country helpers, and IP geolocation.
//!
//! Upstream: <https://github.com/ibericode/vat>
//!
//! ```
//! assert_eq!(laravel_rust_vat::version(), env!("CARGO_PKG_VERSION"));
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// The version of this crate.
///
/// ```
/// assert!(!laravel_rust_vat::version().is_empty());
/// ```
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
