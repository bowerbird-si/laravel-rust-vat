#![no_main]

use laravel_rust_vat_core::parse_check_vat_soap_response;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = parse_check_vat_soap_response(data);
});
