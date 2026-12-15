# Cookbook

Task-oriented recipes for EU B2B checkout, VIES outage handling, Laravel form validation, and deterministic testing without live external services.

## Recipe 1: Validate an EU VAT number and apply B2B reverse charge

**Goal:** Verify a buyer's VAT number, decide whether reverse charge applies, and compute the VAT rate for a cross-border invoice.

**Setup:** Register `VatServiceProvider` in your application, or pass a `Validator` and `Rates` instance in a framework-free service.

```rust
use laravel_rust_vat::{
    Countries, RATE_STANDARD, Rates, Validator, ViesClient, is_eu_reverse_charge,
    parse_vat_number, vat_prefix_to_country_code,
};

#[derive(Debug, PartialEq)]
enum TaxDecision {
    /// Preliminary reverse-charge candidate; confirm buyer ownership (`vies_info`),
    /// goods/services place-of-supply rules, and special territories before zero-rating.
    ReverseChargeCandidate,
    ChargeVat(f64),
    OutsideEu,
    DeferViesCheck,
}

async fn decide_tax<C: ViesClient + Sync>(
    validator: &Validator<C>,
    rates: &Rates,
    seller_country: &str,
    buyer_country: &str,
    buyer_vat: Option<&str>,
) -> Result<TaxDecision, laravel_rust_vat::VatError> {
    let countries = Countries::new();
    if !countries.is_country_code_in_eu(buyer_country) {
        return Ok(TaxDecision::OutsideEu);
    }

    if let Some(vat) = buyer_vat
        && let Some((prefix, _)) = parse_vat_number(vat)
        && vat_prefix_to_country_code(&prefix) == buyer_country
    {
        match validator.validate_vat_number(vat).await {
            Ok(true) if is_eu_reverse_charge(seller_country, buyer_country, true) => {
                return Ok(TaxDecision::ReverseChargeCandidate);
            }
            Ok(true | false) => {}
            Err(err) if err.is_unavailable() => return Ok(TaxDecision::DeferViesCheck),
            Err(err) => return Err(err.into()),
        }
    }

    let rate = rates.get_rate_for_country(buyer_country, RATE_STANDARD).await?;
    Ok(TaxDecision::ChargeVat(rate))
}
```

**How it works and pitfalls:** Checking `vat_prefix_to_country_code(&prefix) == buyer_country` prevents a buyer from claiming reverse charge with a VAT number issued by a different member state (handling `EL` -> `GR` for Greece). `is_eu_reverse_charge` is still only a preliminary check over the 27 EU VAT Directive member states: your checkout must also confirm the VAT number belongs to the buyer (for example, by storing the VIES consultation response and trader name/address), handle goods-only `XI` and special territories (`AX`, `GF`, `GP`, `MQ`, `RE`, `YT`) explicitly, and apply place-of-supply rules. If VIES returns a transient unavailability error (`err.is_unavailable()`), never silently treat the VAT number as valid. Either block checkout with a retry message or queue deferred verification and record the VIES consultation timestamp once confirmed.

## Recipe 2: Validate VAT numbers in Laravel request inputs

**Goal:** Reject invalid or disallowed-country VAT numbers on a checkout form, and return HTTP 503 when VIES is temporarily down.

**Setup:** Register `VatServiceProvider` in `Application::configure()`.

```rust
use laravel::validation::{Rule, Rules};
use laravel_rust_vat::VatRule;

fn checkout_rules() -> Rules {
    Rules::new().field(
        "vat_number",
        [
            Rule::required(),
            VatRule::new()
                .countries(["NL", "BE", "DE", "FR"])
                .check_existence()
                .abort_on_vies_error()
                .message("Enter a valid EU :attribute.")
                .into(),
        ],
    )
}
```

**How it works and pitfalls:** `VatRule` checks syntax first and skips VIES when format validation fails. Omitting `.abort_on_vies_error()` still fails closed by returning a 422 validation error instead of HTTP 503.

## Recipe 3: Test checkout flows with `testing::fake()`

**Goal:** Exercise valid, invalid, and VIES-outage paths in integration tests without contacting the live EC VIES endpoint or GitHub.

**Setup:** Run the test `Application` with `APP_ENV=testing` and `VatServiceProvider` registered.

```rust
use std::collections::BTreeMap;

use jiff::civil::date;
use laravel::Application;
use laravel::validation::{Rule, Rules};
use laravel_rust_vat::{
    Period, RATE_STANDARD, RatesTable, VatRule, VatService, VatServiceProvider,
    date_to_utc_midnight,
    testing::{self, FakeViesOutcome},
};
use serde_json::{Map, json};

async fn test_vat_checkout() -> laravel::Result<()> {
    let app = Application::configure()
        .with_env("APP_ENV", "testing")
        .with_providers(|p| {
            p.add(VatServiceProvider::new());
        })
        .try_create()?;
    app.boot().await?;

    app.scope(|| async {
        let fake = testing::fake().await?;
        let mut table = RatesTable::new();
        table.insert(
            "NL".to_owned(),
            vec![Period::from_date(
                date(2019, 1, 1),
                BTreeMap::from([("standard".to_owned(), 21.0)]),
            )
            .expect("period")],
        );
        fake.vies_valid().with_rates(table);

        let rules = Rules::new().field(
            "vat_number",
            [Rule::from(VatRule::new().check_existence())],
        );
        let payload: Map<String, serde_json::Value> =
            serde_json::from_value(json!({"vat_number": "NL000000000B00"})).expect("obj");
        assert!(rules.validate(&payload).await.is_ok());

        fake.push_vies(FakeViesOutcome::ServiceUnavailable("MS_UNAVAILABLE".to_owned()));
        assert!(rules.validate(&payload).await.is_err());
        fake.assert_vies_called_times(2);

        let service = laravel::resolve::<VatService>().await?;
        let rate = service
            .rate_for_country_on_date(
                "NL",
                date_to_utc_midnight(date(2025, 1, 1)).expect("date"),
                RATE_STANDARD,
            )
            .await
            .expect("rate");
        assert_eq!(rate, 21.0);
        Ok::<(), laravel::Error>(())
    })
    .await
}
```

**How it works and pitfalls:** `testing::fake()` refuses to install outside `APP_ENV=testing` and isolates state to the current `Application` instance, so concurrent tests do not share fake queues.

## Recipe 4: Parse recorded synthetic SOAP responses in unit tests

**Goal:** Test VIES fault handling and company-detail parsing against recorded XML payloads in pure unit tests.

```rust
use laravel_rust_vat::{MockViesClient, MockViesReply, ViesClient};

async fn test_recorded_soap() -> Result<(), laravel_rust_vat::ViesError> {
    let xml = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">
      <soap:Body>
        <ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types">
          <ns2:countryCode>NL</ns2:countryCode>
          <ns2:vatNumber>000000000B00</ns2:vatNumber>
          <ns2:requestDate>2026-01-15+01:00</ns2:requestDate>
          <ns2:valid>true</ns2:valid>
          <ns2:name>EXAMPLE SYNTHETIC TRADING BV</ns2:name>
        </ns2:checkVatResponse>
      </soap:Body>
    </soap:Envelope>"#;

    let client = MockViesClient::with_default(MockViesReply::RawXml(xml.to_vec()));
    let info = client.get_info("NL", "000000000B00").await?;
    assert!(info.valid);
    assert_eq!(info.name.as_deref(), Some("EXAMPLE SYNTHETIC TRADING BV"));
    Ok(())
}
```

**How it works and pitfalls:** `MockViesReply::RawXml` runs the exact same XXE-safe parser used by `HttpViesClient`, giving coverage of namespace prefixes, XML entities, and SOAP faults without live VIES requests.
