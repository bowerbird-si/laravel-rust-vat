#![no_main]

use laravel_rust_vat_core::{parse_cache_json, parse_rates_response};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = parse_rates_response(data);
    let _ = parse_cache_json(data);
});
