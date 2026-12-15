//! Quick start: the README shows this program, and CI builds and runs it.

use std::collections::BTreeMap;

use jiff::civil::date;
use laravel_rust_vat::{
    Countries, Period, RATE_STANDARD, Rates, RatesTable, StaticRatesClient, VatRule, date_to_utc_midnight,
    is_eu_reverse_charge, validate_vat_number_format,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Validate EU VAT number syntax locally (synthetic unassignable VAT number).
    let valid_nl = validate_vat_number_format("NL000000000B00");
    let invalid_gr = validate_vat_number_format("GR000000000"); // Greece uses EL for VAT
    assert!(valid_nl);
    assert!(!invalid_gr);

    // Check EU membership and B2B reverse charge.
    let countries = Countries::new();
    let in_eu = countries.is_country_code_in_eu("NL");
    let reverse_charge = is_eu_reverse_charge("NL", "DE", true);
    assert!(in_eu);
    assert!(reverse_charge);

    // Look up a historical VAT rate using an offline static rates table.
    let mut table = RatesTable::new();
    table.insert(
        "NL".to_owned(),
        vec![Period::from_date(
            date(2019, 1, 1),
            BTreeMap::from([("standard".to_owned(), 21.0), ("reduced".to_owned(), 9.0)]),
        )?],
    );
    let rates = Rates::builder()
        .client(StaticRatesClient::with_table(table))
        .build();
    let nl_standard = rates
        .get_rate_for_country_on_date("NL", date_to_utc_midnight(date(2025, 1, 1))?, RATE_STANDARD)
        .await?;
    assert_eq!(nl_standard, 21.0);

    // Build a Laravel validation rule for EU VAT numbers.
    let _rule = VatRule::new().countries(["NL", "DE"]);

    println!("NL standard rate: {nl_standard}% (reverse charge NL->DE: {reverse_charge})");
    Ok(())
}
