#![no_main]

use laravel_rust_vat_core::parse_check_vat_soap_response;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(resp) = parse_check_vat_soap_response(data) {
        assert!(!resp.country_code.is_empty());
        assert!(!resp.vat_number.is_empty());
    }
});
