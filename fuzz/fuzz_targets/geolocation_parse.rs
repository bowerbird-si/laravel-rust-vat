#![no_main]

use laravel_rust_vat_core::{parse_ip2c_response, parse_ip2country_response};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = parse_ip2country_response(data);
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = parse_ip2c_response(text);
    }
});
