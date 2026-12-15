//! Integration tests for the Laravel for Rust adapter (`VatRule`, `VatConfig`,
//! `VatServiceProvider`, `VatService`, `CacheRatesStore`, and `testing::fake()`).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::time::Duration;

use jiff::civil::date;
use laravel::Application;
use laravel::validation::{Rule, Rules, ValidationError};
use laravel_rust_vat::{
    CacheRatesStore, MockViesClient, MockViesReply, Period, RATE_STANDARD, Rates, RatesTable,
    StaticRatesClient, VatConfig, VatRule, VatService, VatServiceProvider, date_to_utc_midnight,
    testing::{self, FakeViesOutcome},
};
use serde_json::{Map, Value, json};

fn input(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(object) => object,
        other => panic!("expected an object, got {other}"),
    }
}

fn sample_table() -> RatesTable {
    let mut table = RatesTable::new();
    table.insert(
        "NL".to_owned(),
        vec![
            Period::from_date(
                date(2019, 1, 1),
                BTreeMap::from([("standard".to_owned(), 21.0), ("reduced".to_owned(), 9.0)]),
            )
            .expect("period"),
        ],
    );
    table
}

#[tokio::test]
async fn vat_rule_format_only_optional_required_and_countries() {
    let optional = Rules::new().field("vat_number", [Rule::from(VatRule::new())]);
    for val in [
        json!({}),
        json!({"vat_number": null}),
        json!({"vat_number": ""}),
        json!({"vat_number": "NL000000000B00"}),
        json!({"vat_number": "nl000000000b00"}),
    ] {
        assert!(optional.validate(&input(val)).await.is_ok());
    }

    for invalid in [
        json!({"vat_number": 12345}),
        json!({"vat_number": "GR000000000"}),
        json!({"vat_number": "DE000000000\n"}),
        json!({"vat_number": "US000000000"}),
    ] {
        assert!(optional.validate(&input(invalid)).await.is_err());
    }

    let required = Rules::new().field("vat_number", [Rule::required(), VatRule::new().into()]);
    assert!(required.validate(&input(json!({}))).await.is_err());
    assert!(
        required
            .validate(&input(json!({"vat_number": ""})))
            .await
            .is_err()
    );

    let restricted = Rules::new()
        .field(
            "vat_number",
            [Rule::from(
                VatRule::new()
                    .countries(["nl", "be"])
                    .message("Enter a Benelux :attribute."),
            )],
        )
        .label("vat_number", "VAT ID");

    assert!(
        restricted
            .validate(&input(json!({"vat_number": "NL000000000B00"})))
            .await
            .is_ok()
    );
    let Err(ValidationError::Invalid(errors)) = restricted
        .validate(&input(json!({"vat_number": "DE000000000"})))
        .await
    else {
        panic!("expected validation failure for disallowed country");
    };
    assert_eq!(errors.errors()["vat_number"], ["Enter a Benelux VAT ID."]);
}

#[tokio::test]
async fn vat_rule_with_vies_client_fails_closed_on_outage_and_short_circuits() {
    let valid_mock = MockViesClient::always_valid();
    let rule = Rules::new().field(
        "vat_number",
        [Rule::from(VatRule::new().with_vies_client(valid_mock.clone()))],
    );
    assert!(
        rule.validate(&input(json!({"vat_number": "NL000000000B00"})))
            .await
            .is_ok()
    );
    assert_eq!(
        valid_mock.calls(),
        vec![("NL".to_owned(), "000000000B00".to_owned())]
    );

    // Invalid format short-circuits without calling VIES.
    let short_circuit_mock = MockViesClient::always_valid();
    let sc_rules = Rules::new().field(
        "vat_number",
        [Rule::from(
            VatRule::new().with_vies_client(short_circuit_mock.clone()),
        )],
    );
    assert!(
        sc_rules
            .validate(&input(json!({"vat_number": "GR000000000"})))
            .await
            .is_err()
    );
    assert!(short_circuit_mock.calls().is_empty());

    // VIES outage fails closed as a validation error by default (never passes!).
    let outage_mock = MockViesClient::with_default(MockViesReply::Unavailable("MS_UNAVAILABLE".to_owned()));
    let outage_rules = Rules::new().field(
        "vat_number",
        [Rule::from(VatRule::new().with_vies_client(outage_mock))],
    );
    assert!(matches!(
        outage_rules
            .validate(&input(json!({"vat_number": "DE000000000"})))
            .await,
        Err(ValidationError::Invalid(_))
    ));

    // With abort_on_vies_error(), transient outage returns RuleError::Failed (HTTP 503).
    let outage_mock_abort =
        MockViesClient::with_default(MockViesReply::Unavailable("MS_UNAVAILABLE".to_owned()));
    let abort_rules = Rules::new().field(
        "vat_number",
        [Rule::from(
            VatRule::new()
                .with_vies_client(outage_mock_abort)
                .abort_on_vies_error(),
        )],
    );
    assert!(matches!(
        abort_rules
            .validate(&input(json!({"vat_number": "DE000000000"})))
            .await,
        Err(ValidationError::Failed(_))
    ));
}

#[tokio::test]
async fn provider_testing_fake_and_cache_rates_store_end_to_end() -> laravel::Result<()> {
    let app = Application::configure()
        .with_env("APP_ENV", "testing")
        .with_providers(|providers| {
            providers.add(VatServiceProvider::new());
        })
        .try_create()?;
    app.boot().await?;

    app.scope(|| async {
        let fake = testing::fake().await?;
        fake.vies_valid().with_rates(sample_table());

        // Rule resolves VatService from container automatically.
        let rules = Rules::new().field("vat_number", [Rule::from(VatRule::new().check_existence())]);
        assert!(
            rules
                .validate(&input(json!({"vat_number": "NL000000000B00"})))
                .await
                .is_ok()
        );
        fake.assert_vies_called_times(1);

        // Queue an outage and confirm VatRule fails closed.
        fake.push_vies(FakeViesOutcome::ServiceUnavailable("TIMEOUT".to_owned()));
        assert!(
            rules
                .validate(&input(json!({"vat_number": "DE000000000"})))
                .await
                .is_err()
        );
        fake.assert_vies_called_times(2);

        // VatService resolves fake rates without network I/O.
        let service = laravel::resolve::<VatService>().await?;
        let nl_rate = service
            .rate_for_country_on_date(
                "NL",
                date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                RATE_STANDARD,
            )
            .await
            .expect("rate");
        assert_eq!(nl_rate, 21.0);

        // CacheRatesStore round-trips through Laravel's default cache store and supports stale fallback.
        let cache_store =
            CacheRatesStore::named(None, "test:laravel_rust_vat:rates", Duration::from_secs(3600));
        let static_client = StaticRatesClient::with_table(sample_table());
        let rates1 = Rates::builder()
            .client(static_client.clone())
            .store(cache_store.clone())
            .refresh_interval(Duration::from_secs(3600))
            .build();
        assert_eq!(
            rates1
                .get_rate_for_country_on_date(
                    "NL",
                    date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                    RATE_STANDARD,
                )
                .await
                .expect("r1"),
            21.0
        );
        assert_eq!(static_client.call_count(), 1);

        // Second Rates instance hits Laravel cache without calling client.
        let unused_client = StaticRatesClient::with_table(sample_table());
        let rates2 = Rates::builder()
            .client(unused_client.clone())
            .store(cache_store.clone())
            .refresh_interval(Duration::from_secs(3600))
            .build();
        assert_eq!(
            rates2
                .get_rate_for_country_on_date(
                    "NL",
                    date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                    "reduced",
                )
                .await
                .expect("r2"),
            9.0
        );
        assert_eq!(unused_client.call_count(), 0);

        // Stale cache fallback when remote client fails.
        let failing_client = StaticRatesClient::failing("upstream down");
        let rates3 = Rates::builder()
            .client(failing_client.clone())
            .store(cache_store)
            .refresh_interval(Duration::ZERO)
            .build();
        assert_eq!(
            rates3
                .get_rate_for_country_on_date(
                    "NL",
                    date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                    RATE_STANDARD,
                )
                .await
                .expect("stale"),
            21.0
        );
        assert_eq!(failing_client.call_count(), 1);

        Ok::<(), laravel::Error>(())
    })
    .await?;

    Ok(())
}

#[tokio::test]
async fn testing_fake_refuses_non_testing_environment() -> laravel::Result<()> {
    let app = Application::configure()
        .with_env("APP_ENV", "production")
        .with_providers(|providers| {
            providers.add(VatServiceProvider::new());
        })
        .try_create()?;
    app.boot().await?;

    let result = app.scope(|| async { testing::fake().await }).await;
    assert!(result.is_err());
    Ok(())
}

#[test]
fn vat_config_rejects_insecure_and_invalid_settings() {
    assert!(VatConfig::default().validate().is_ok());

    let mut bad_vies = VatConfig::default();
    bad_vies.vies_endpoint = "http://vies.example.test/checkVatService".to_owned();
    assert!(bad_vies.validate().is_err());

    let mut bad_ttl = VatConfig::default();
    bad_ttl.rates_refresh_interval = Duration::from_secs(3600).into();
    bad_ttl.rates_stale_ttl = Duration::from_secs(60).into();
    assert!(bad_ttl.validate().is_err());
}
