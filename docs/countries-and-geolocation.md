# Countries and geolocation

Look up ISO-3166-1-alpha2 country names, test EU VAT territory membership, evaluate EU B2B reverse-charge eligibility, and map public IP addresses to country codes.

## Country table and EU membership

`Countries` holds all 249 ISO-3166-1-alpha2 entries plus `XI` for Northern Ireland (250 entries total) in exact PHP iteration order. All lookups are case-sensitive uppercase codes.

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

`eu_country_codes()` matches `ibericode/vat`'s 34-code list: the 27 EU member states plus `AX` (Åland Islands), `GF` (French Guiana), `GP` (Guadeloupe), `MQ` (Martinique), `RE` (Réunion), `XI` (Northern Ireland), and `YT` (Mayotte), with `GB` excluded post-Brexit. Note that under European Commission EU VAT Directive territorial scope rules, `AX` and the French outermost regions (`GF`, `GP`, `MQ`, `RE`, `YT`) are excluded from the EU VAT area, and `XI` is covered for trade in goods only under the Windsor Framework.

## Preliminary EU B2B reverse-charge check

`is_eu_reverse_charge(seller_country, buyer_country, has_valid_buyer_vat)` is a preliminary helper — not a complete tax determination — that checks whether both codes are among the 27 EU VAT Directive member states, whether the countries differ, and whether the caller already confirmed a valid buyer VAT number belonging to the buyer:

```rust
use laravel_rust_vat::{is_eu_reverse_charge, vat_prefix_to_country_code};

assert!(is_eu_reverse_charge("NL", "DE", true));
assert!(!is_eu_reverse_charge("NL", "DE", false)); // buyer VAT not verified
assert!(!is_eu_reverse_charge("NL", "NL", true));  // domestic supply
assert!(!is_eu_reverse_charge("NL", "US", true));  // non-EU export
assert!(!is_eu_reverse_charge("NL", "XI", true));  // XI is goods-only; handle explicitly
assert_eq!(vat_prefix_to_country_code("EL"), "GR");
```

`is_eu_reverse_charge` excludes territories outside the EU VAT Directive (`AX`, `GF`, `GP`, `MQ`, `RE`, `YT`) and goods-only `XI`. Applications must still verify that the VIES-validated VAT number belongs to the buyer (including matching its VAT prefix to `buyer_country` via `vat_prefix_to_country_code`), apply place-of-supply rules for goods versus services, and handle special territories explicitly.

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
