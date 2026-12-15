//! Quick start: the README shows this program, and CI builds and runs it.

use laravel_rust_vat::{
    Countries, VatRule, is_eu_reverse_charge, parse_rates_response, parse_vat_number,
    validate_vat_number_format, vat_prefix_to_country_code,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Validate EU VAT number syntax locally (provably unassignable synthetic VAT number).
    assert!(validate_vat_number_format("NL000000000B00"));
    assert!(!validate_vat_number_format("GR000000000")); // Greece uses EL for VAT

    // Parse prefix, check EU membership, and run a preliminary reverse-charge check.
    let (prefix, _number) = parse_vat_number("de000000000").ok_or("invalid VAT format")?;
    let buyer_country = vat_prefix_to_country_code(&prefix);
    let countries = Countries::new();
    assert!(countries.is_country_code_in_eu(buyer_country));
    let reverse_charge = is_eu_reverse_charge("NL", buyer_country, true);
    assert!(reverse_charge);

    // Parse an offline VAT rates payload and inspect the standard rate.
    let payload =
        br#"{"items":{"NL":[{"effective_from":"2019-01-01","rates":{"standard":21.0,"reduced":9.0}}]}}"#;
    let table = parse_rates_response(payload)?;
    let nl_standard = table["NL"][0].rate("standard")?;
    assert_eq!(nl_standard, 21.0);

    // Build a Laravel validation rule for EU VAT numbers.
    let _rule = VatRule::new().countries(["NL", "DE"]);

    println!("NL standard rate: {nl_standard}% (reverse charge NL->{buyer_country}: {reverse_charge})");
    Ok(())
}
