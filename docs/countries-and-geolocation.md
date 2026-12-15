# Countries and geolocation

Look up ISO-3166-1-alpha2 country names, test EU VAT territory membership, evaluate EU B2B reverse-charge eligibility, and map public IP addresses to country codes.

## Country table and EU membership

`Countries` holds all 250 ISO-3166-1-alpha2 entries (plus `XI` for Northern Ireland) in exact PHP iteration order. All lookups are case-sensitive uppercase codes.

```rust
use laravel_rust_vat::Countries;

let countries = Countries::new();
assert_eq!(countries.len(), 250);
assert_eq!(countries.get("NL").ok(), Some("Netherlands"));
assert!(countries.has_country_code("XI"));
assert!(countries.is_country_code_in_eu("NL"));
assert!(countries.is_country_code_in_eu("XI"));
assert!(!countries.is_country_code_in_eu("GB"));
assert!(!countries.has_country_code("EL")); // ISO code for Greece is GR
```

`eu_country_codes()` returns the 34 EU VAT territory codes: the 27 EU member states plus `AX` (Åland Islands), `GF` (French Guiana), `GP` (Guadeloupe), `MQ` (Martinique), `RE` (Réunion), `XI` (Northern Ireland), and `YT` (Mayotte). `GB` is excluded post-Brexit.

## EU B2B reverse charge

`is_eu_reverse_charge(seller_country, buyer_country, has_valid_buyer_vat)` implements the EU Directive 2006/112/EC cross-border B2B reverse-charge check:

```rust
use laravel_rust_vat::is_eu_reverse_charge;

assert!(is_eu_reverse_charge("NL", "DE", true));
assert!(!is_eu_reverse_charge("NL", "DE", false)); // buyer VAT not verified
assert!(!is_eu_reverse_charge("NL", "NL", true));  // domestic supply
assert!(!is_eu_reverse_charge("NL", "US", true));  // non-EU export
```

Reverse charge applies only when both countries are in `Countries::eu_country_codes()`, they differ, and `has_valid_buyer_vat` is `true`.

## IP geolocation

`Geolocator` supports `"ip2c.org"` (default) and `"ip2country.info"` (deprecated upstream since December 2022). Unknown service names return `VatError::InvalidGeolocationService`.

```rust
use laravel_rust_vat::{GeolocationService, Geolocator};

async fn locate(ip: &str) -> Result<Option<String>, laravel_rust_vat::VatError> {
    let geolocator = Geolocator::for_service(GeolocationService::Ip2c)?;
    Ok(geolocator.locate_ip_address(ip).await?)
}
```

Empty strings and non-IP strings return `Ok(None)` locally without issuing any HTTP request. HTTP 4xx/5xx responses, `"ZZ"` (unknown), and malformed replies also resolve to `Ok(None)`. For unit tests, construct `Geolocator::with_client(...)` with a mock `GeolocatorClient` so tests never hit external endpoints.
