# Validation and VIES

Validate EU VAT number syntax across all 29 member-state formats, check ISO country codes and public IP addresses, and verify VAT registration against the European Commission VIES service.

## Format validation

`validate_vat_number_format` checks the 2-letter VAT prefix and country-specific structure in linear time without network calls. ASCII case is normalized (`nl000000000b00` matches `NL000000000B00`). Greece uses the VAT prefix `EL`, not ISO `GR`, and Northern Ireland uses `XI`.

```rust
use laravel_rust_vat::{parse_vat_number, validate_vat_number_format};

assert!(validate_vat_number_format("NL000000000B00"));
assert!(validate_vat_number_format("EL000000000"));
assert!(validate_vat_number_format("XI000 0000 00"));
assert!(!validate_vat_number_format("GR000000000"));
assert!(!validate_vat_number_format("DE000000000\n"));

let parsed = parse_vat_number("nl000000000b00");
assert_eq!(parsed, Some(("NL".to_owned(), "000000000B00".to_owned())));
```

Format validation checks syntax only; it does not prove that a tax authority issued the number.

## VIES existence checks

`Validator::validate_vat_number` runs format validation first and short-circuits to `Ok(false)` without calling VIES when syntax is invalid. When syntax passes, it queries the configured `ViesClient`:

```rust
use laravel_rust_vat::{MockViesClient, Validator, ViesError};

async fn verify_vat(vat: &str) -> Result<bool, ViesError> {
    let validator = Validator::new(MockViesClient::always_valid());
    validator.validate_vat_number(vat).await
}
```

For production lookups, construct `HttpViesClient::builder().build()?` (HTTPS only, 10-second timeout, 64 KiB response cap, redirects disabled) or resolve `VatService` from Laravel's container.

### Handling VIES errors and outages

VIES frequently returns transient member-state outages and rate-limit faults. Every `ViesError` fails closed and is never converted to `Ok(true)`:

| Error variant | Meaning | `is_unavailable()` | Recommended action |
| --- | --- | --- | --- |
| `ViesError::ServiceUnavailable` | SOAP fault matching `MS_UNAVAILABLE`, `SERVICE_UNAVAILABLE`, `TIMEOUT`, `MS_MAX_CONCURRENT_REQ`, `GLOBAL_MAX_CONCURRENT_REQ`, or `IP_BLOCKED`, or HTTP 429/502/503/504 | `true` | Retry with backoff or defer verification; do not mark valid |
| `ViesError::Timeout` | Request exceeded `vies_timeout` | `true` | Retry with backoff |
| `ViesError::Fault` | Definitive SOAP fault such as `INVALID_INPUT` | `false` | Reject the input |
| `ViesError::MalformedResponse` | Invalid XML, forbidden DTD/entity, or missing/non-boolean `<valid>` | `false` | Fail closed and log `error.category()` |
| `ViesError::ResponseTooLarge` | Response exceeded `vies_max_response_bytes` | `false` | Fail closed |
| `ViesError::InvalidInput` | Invalid country code or VAT characters before sending | `false` | Reject input |
| `ViesError::Http` | Transport error or unexpected HTTP status (for example HTTP 500 without SOAP fault) | `false` | Fail closed |

Use `is_transient_fault(fault_string)` to apply the exact upstream PHP `ViesServiceUnavailableException::isTransientFault` classification to raw fault text.

## Laravel `VatRule`

`VatRule` implements `laravel::validation::ValidationRule` and converts into `laravel::validation::Rule`. Blank values (`None`, `null`, `""`) are skipped like other Laravel rules; add `Rule::required()` for mandatory fields.

```rust
use laravel::validation::{Rule, Rules};
use laravel_rust_vat::VatRule;

let rules = Rules::new().field(
    "vat_number",
    [
        Rule::required(),
        VatRule::new()
            .countries(["NL", "BE", "DE"])
            .check_existence()
            .message("The :attribute is not a valid Benelux or German VAT number.")
            .into(),
    ],
);
```

- `VatRule::new()` checks format locally with no network calls.
- `.countries([...])` restricts accepted VAT prefixes (ASCII case-insensitive).
- `.check_existence()` queries VIES through the registered `VatService` singleton.
- `.with_vies_client(client)` attaches an explicit `ViesClient` (useful in unit tests without booting an app).
- `.abort_on_vies_error()` converts VIES outages into HTTP 503 (`RuleError::Failed`) and other VIES errors into HTTP 502 instead of a 422 validation error. Both modes fail closed.

## Country code and IP address validation

- `validate_country_code(code)` checks case-sensitive membership in the 250-entry ISO-3166-1-alpha2 table (including `XI`, excluding `EL`).
- `validate_ip_address(ip)` matches PHP 8.4 `filter_var($ip, FILTER_VALIDATE_IP, FILTER_FLAG_NO_PRIV_RANGE | FILTER_FLAG_NO_RES_RANGE)`.
