#![no_main]

use laravel_rust_vat_core::{
    parse_vat_number, validate_country_code, validate_ip_address, validate_vat_number_format,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let valid = validate_vat_number_format(text);
        let parsed = parse_vat_number(text);
        assert_eq!(valid, parsed.is_some());
        let _ = validate_country_code(text);
        let _ = validate_ip_address(text);
    }
});
