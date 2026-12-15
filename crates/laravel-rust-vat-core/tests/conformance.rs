//! Conformance tests verifying `laravel-rust-vat-core` against all 234 PHP 8.4.27 fixtures.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use jiff::Timestamp;
use jiff::civil::date;
use laravel_rust_vat_core::{
    ClientError, Countries, FileRatesStore, FixedClock, GeolocationService, Geolocator, MockViesClient,
    MockViesReply, NoopRatesStore, Period, RATE_STANDARD, Rates, RatesTable, StaticRatesClient, Validator,
    VatError, ViesClient, ViesError, ViesResponse, date_to_utc_midnight, is_transient_fault,
    parse_rates_response, parse_vat_number, validate_country_code, validate_ip_address,
    validate_vat_number_format,
};
use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn load_pair(group: &str) -> (Vec<Value>, BTreeMap<String, Value>) {
    let root = repo_root();
    let cases_text =
        fs::read_to_string(root.join(format!("conformance/cases/{group}.json"))).expect("read cases file");
    let fixture_text = fs::read_to_string(root.join(format!("conformance/fixtures/{group}.json")))
        .expect("read fixture file");
    let cases_json: Value = serde_json::from_str(&cases_text).expect("parse cases json");
    let fixture_json: Value = serde_json::from_str(&fixture_text).expect("parse fixture json");

    let cases = cases_json["cases"].as_array().expect("cases array").clone();
    let mut expected = BTreeMap::new();
    for item in fixture_json["cases"].as_array().expect("fixture cases") {
        let id = item["id"].as_str().expect("case id").to_owned();
        expected.insert(id, item["out"].clone());
    }
    assert_eq!(
        cases.len(),
        expected.len(),
        "group {group}: case count differs from fixture count"
    );
    (cases, expected)
}

fn sample_rates_table() -> RatesTable {
    let mut table = RatesTable::new();
    table.insert(
        "NL".to_owned(),
        vec![
            Period::from_date(
                date(2000, 1, 1),
                BTreeMap::from([("standard".to_owned(), 19.0), ("reduced".to_owned(), 6.0)]),
            )
            .expect("nl 2000"),
            Period::from_date(
                date(2012, 1, 1),
                BTreeMap::from([("standard".to_owned(), 21.0), ("reduced".to_owned(), 6.0)]),
            )
            .expect("nl 2012"),
            Period::from_date(
                date(2019, 1, 1),
                BTreeMap::from([("standard".to_owned(), 21.0), ("reduced".to_owned(), 9.0)]),
            )
            .expect("nl 2019"),
        ],
    );
    table.insert(
        "ES".to_owned(),
        vec![
            Period::from_date(
                date(2012, 9, 1),
                BTreeMap::from([
                    ("standard".to_owned(), 21.0),
                    ("reduced".to_owned(), 10.0),
                    ("super_reduced".to_owned(), 4.0),
                ]),
            )
            .expect("es 2012"),
        ],
    );
    table.insert(
        "BE".to_owned(),
        vec![
            Period::from_date(
                date(2000, 1, 1),
                BTreeMap::from([
                    ("standard".to_owned(), 21.0),
                    ("reduced1".to_owned(), 6.0),
                    ("reduced2".to_owned(), 12.0),
                    ("parking".to_owned(), 12.0),
                ]),
            )
            .expect("be 2000"),
        ],
    );
    table
}

#[test]
fn conformance_countries() {
    let (cases, expected) = load_pair("countries");
    let countries = Countries::new();

    for case in cases {
        let id = case["id"].as_str().expect("id");
        let exp = &expected[id];
        match case["fn"].as_str().expect("fn") {
            "countries.all" => {
                let got: Vec<Value> = countries
                    .iter()
                    .map(|(code, name)| serde_json::json!({ "code": code, "name": name }))
                    .collect();
                assert_eq!(
                    countries.len(),
                    exp["count"].as_u64().expect("count") as usize,
                    "case {id}: count mismatch"
                );
                assert_eq!(Value::Array(got), exp["entries"], "case {id}: entries mismatch");
            }
            "countries.eu_codes" => {
                let got: Vec<Value> = countries
                    .eu_country_codes()
                    .iter()
                    .map(|c| Value::String((*c).to_owned()))
                    .collect();
                assert_eq!(Value::Array(got), *exp, "case {id}: EU codes mismatch");
            }
            "countries.has_code" => {
                let code = case["code"].as_str().expect("code");
                assert_eq!(
                    countries.has_country_code(code),
                    exp.as_bool().expect("bool"),
                    "case {id}: has_country_code({code:?}) mismatch"
                );
            }
            "countries.get_name" => {
                let code = case["code"].as_str().expect("code");
                if exp["ok"].as_bool().expect("ok") {
                    assert_eq!(
                        countries.get(code).expect("valid country"),
                        exp["value"].as_str().expect("name"),
                        "case {id}: get({code:?}) mismatch"
                    );
                } else {
                    assert!(
                        matches!(countries.get(code), Err(VatError::InvalidCountryCode(_))),
                        "case {id}: expected InvalidCountryCode for {code:?}"
                    );
                }
            }
            "countries.is_eu" => {
                let code = case["code"].as_str().expect("code");
                assert_eq!(
                    countries.is_country_code_in_eu(code),
                    exp.as_bool().expect("bool"),
                    "case {id}: is_country_code_in_eu({code:?}) mismatch"
                );
            }
            "countries.offset_set" | "countries.offset_unset" => {
                // Diverged (countries.immutable): PHP throws at runtime; Rust table is immutable by type.
                assert_eq!(
                    exp["ok"].as_bool(),
                    Some(false),
                    "case {id}: PHP fixture confirms mutation is disallowed"
                );
            }
            other => panic!("case {id}: unexpected fn {other}"),
        }
    }
}

#[tokio::test]
async fn conformance_validator() {
    let (cases, expected) = load_pair("validator");

    for case in cases {
        let id = case["id"].as_str().expect("id");
        let exp = &expected[id];
        match case["fn"].as_str().expect("fn") {
            "validator.vat_format" => {
                let vat = case["vat"].as_str().expect("vat");
                if id == "vat-format-trailing-newline-php" {
                    // Diverged: PHP PCRE `$` matches trailing `\n`; Rust deliberately rejects it.
                    assert_eq!(exp.as_bool(), Some(true), "case {id}: PHP fixture baseline");
                    assert!(
                        !validate_vat_number_format(vat),
                        "case {id}: Rust must reject trailing newline"
                    );
                    continue;
                }
                assert_eq!(
                    validate_vat_number_format(vat),
                    exp.as_bool().expect("bool"),
                    "case {id}: validate_vat_number_format({vat:?}) mismatch"
                );
            }
            "validator.vat_existence" => {
                let vat = case["vat"].as_str().expect("vat");
                let (cc, num) = parse_vat_number(vat).unwrap_or_default();
                let reply = match case["vies_result"].as_str().expect("vies_result") {
                    "valid" => MockViesReply::Response(ViesResponse::new(cc, num, true)),
                    "invalid" => MockViesReply::Response(ViesResponse::new(cc, num, false)),
                    "unavailable" => MockViesReply::Unavailable("MS_UNAVAILABLE".to_owned()),
                    "fault" => MockViesReply::Fault("INVALID_INPUT".to_owned()),
                    other => panic!("case {id}: unknown vies_result {other}"),
                };
                let mock = MockViesClient::with_default(reply);
                let validator = Validator::new(mock.clone());
                let res = validator.validate_vat_number(vat).await;
                let calls = mock.calls();

                assert_eq!(
                    !calls.is_empty(),
                    exp["vies_called"].as_bool().expect("vies_called"),
                    "case {id}: vies_called mismatch"
                );
                if let Some((cc, num)) = calls.first() {
                    assert_eq!(
                        Some(cc.as_str()),
                        exp["seen_country"].as_str(),
                        "case {id}: seen_country mismatch"
                    );
                    assert_eq!(
                        Some(num.as_str()),
                        exp["seen_number"].as_str(),
                        "case {id}: seen_number mismatch"
                    );
                }

                if exp["ok"].as_bool().expect("ok") {
                    assert_eq!(
                        res.expect("expected Ok"),
                        exp["value"].as_bool().expect("value"),
                        "case {id}: value mismatch"
                    );
                } else {
                    let err = res.expect_err("expected Err");
                    assert_eq!(
                        err.is_unavailable(),
                        exp["is_unavailable"].as_bool().expect("is_unavailable"),
                        "case {id}: is_unavailable mismatch for {err:?}"
                    );
                }
            }
            "validator.country_code" => {
                let code = case["code"].as_str().expect("code");
                assert_eq!(
                    validate_country_code(code),
                    exp.as_bool().expect("bool"),
                    "case {id}: validate_country_code({code:?}) mismatch"
                );
            }
            "validator.ip_address" => {
                let ip = case["ip"].as_str().expect("ip");
                assert_eq!(
                    validate_ip_address(ip),
                    exp.as_bool().expect("bool"),
                    "case {id}: validate_ip_address({ip:?}) mismatch"
                );
            }
            other => panic!("case {id}: unexpected fn {other}"),
        }
    }
}

#[tokio::test]
async fn conformance_vies() {
    let (cases, expected) = load_pair("vies");

    for case in cases {
        let id = case["id"].as_str().expect("id");
        let exp = &expected[id];
        match case["fn"].as_str().expect("fn") {
            "vies.is_transient" => {
                let fault = case["fault"].as_str().expect("fault");
                assert_eq!(
                    is_transient_fault(fault),
                    exp.as_bool().expect("bool"),
                    "case {id}: is_transient_fault({fault:?}) mismatch"
                );
            }
            "vies.check_vat" => {
                let country = case["country"].as_str().expect("country");
                let number = case["number"].as_str().expect("number");
                let response_obj = case["response"].as_object().expect("response obj");
                let xml = if let Some(valid) = response_obj.get("valid").and_then(Value::as_bool) {
                    format!(
                        "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><ns2:checkVatResponse xmlns:ns2=\"urn:ec.europa.eu:taxud:vies:services:checkVat:types\"><ns2:countryCode>{country}</ns2:countryCode><ns2:vatNumber>{number}</ns2:vatNumber><ns2:valid>{valid}</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"
                    )
                } else {
                    format!(
                        "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><ns2:checkVatResponse xmlns:ns2=\"urn:ec.europa.eu:taxud:vies:services:checkVat:types\"><ns2:countryCode>{country}</ns2:countryCode><ns2:vatNumber>{number}</ns2:vatNumber></ns2:checkVatResponse></soap:Body></soap:Envelope>"
                    )
                };
                let mock = MockViesClient::with_default(MockViesReply::RawXml(xml.into_bytes()));
                let res = mock.check_vat(country, number).await;
                if exp["ok"].as_bool().expect("ok") {
                    assert_eq!(
                        res.expect("ok check_vat"),
                        exp["value"].as_bool().expect("value"),
                        "case {id}: check_vat mismatch"
                    );
                } else {
                    assert!(
                        matches!(res, Err(ViesError::MalformedResponse(_))),
                        "case {id}: expected MalformedResponse, got {res:?}"
                    );
                }
            }
            "vies.get_info" => {
                let country = case["country"].as_str().expect("country");
                let number = case["number"].as_str().expect("number");
                let resp = &case["response"];
                let xml = format!(
                    concat!(
                        "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\">",
                        "<soap:Body><ns2:checkVatResponse xmlns:ns2=\"urn:ec.europa.eu:taxud:vies:services:checkVat:types\">",
                        "<ns2:countryCode>{cc}</ns2:countryCode>",
                        "<ns2:vatNumber>{num}</ns2:vatNumber>",
                        "<ns2:requestDate>{date}</ns2:requestDate>",
                        "<ns2:valid>{valid}</ns2:valid>",
                        "<ns2:name>{name}</ns2:name>",
                        "<ns2:address>{addr}</ns2:address>",
                        "</ns2:checkVatResponse></soap:Body></soap:Envelope>"
                    ),
                    cc = resp["countryCode"].as_str().expect("cc"),
                    num = resp["vatNumber"].as_str().expect("num"),
                    date = resp["requestDate"].as_str().expect("date"),
                    valid = resp["valid"].as_bool().expect("valid"),
                    name = resp["name"].as_str().expect("name"),
                    addr = resp["address"].as_str().expect("addr"),
                );
                let mock = MockViesClient::with_default(MockViesReply::RawXml(xml.into_bytes()));
                let info = mock.get_info(country, number).await.expect("get_info");
                assert_eq!(
                    info.country_code,
                    exp["countryCode"].as_str().expect("cc"),
                    "case {id}"
                );
                assert_eq!(
                    info.vat_number,
                    exp["vatNumber"].as_str().expect("num"),
                    "case {id}"
                );
                assert_eq!(
                    info.request_date.as_deref(),
                    exp["requestDate"].as_str(),
                    "case {id}"
                );
                assert_eq!(info.valid, exp["valid"].as_bool().expect("valid"), "case {id}");
                assert_eq!(info.name.as_deref(), exp["name"].as_str(), "case {id}");
                assert_eq!(info.address.as_deref(), exp["address"].as_str(), "case {id}");
            }
            other => panic!("case {id}: unexpected fn {other}"),
        }
    }
}

#[tokio::test]
async fn conformance_rates() {
    let (cases, expected) = load_pair("rates");

    for case in cases {
        let id = case["id"].as_str().expect("id");
        let exp = &expected[id];
        match case["fn"].as_str().expect("fn") {
            "rates.constant_standard" => {
                assert_eq!(RATE_STANDARD, exp.as_str().expect("const"), "case {id}");
            }
            "rates.on_date" => {
                let rates = Rates::builder()
                    .client(StaticRatesClient::with_table(sample_rates_table()))
                    .store(NoopRatesStore)
                    .build();
                let country = case["country"].as_str().expect("country");
                let dt = Timestamp::from_str(case["date"].as_str().expect("date")).expect("ts");
                let level = case["level"].as_str().expect("level");
                let res = rates.get_rate_for_country_on_date(country, dt, level).await;
                if exp["ok"].as_bool().expect("ok") {
                    assert_eq!(
                        res.expect("rate"),
                        exp["value"].as_f64().expect("f64"),
                        "case {id}"
                    );
                } else {
                    assert!(res.is_err(), "case {id}: expected error, got {res:?}");
                }
            }
            "rates.unsorted_periods" => {
                let mut table = RatesTable::new();
                table.insert(
                    "NL".to_owned(),
                    vec![
                        Period::from_date(date(2010, 1, 1), BTreeMap::from([("standard".to_owned(), 19.0)]))
                            .expect("p1"),
                        Period::from_date(date(2020, 1, 1), BTreeMap::from([("standard".to_owned(), 21.0)]))
                            .expect("p2"),
                        Period::from_date(date(2015, 1, 1), BTreeMap::from([("standard".to_owned(), 20.5)]))
                            .expect("p3"),
                    ],
                );
                let rates = Rates::builder()
                    .client(StaticRatesClient::with_table(table))
                    .build();
                let country = case["country"].as_str().expect("country");
                let mut got = Vec::new();
                for d in case["dates"].as_array().expect("dates") {
                    let ts = Timestamp::from_str(d.as_str().expect("d")).expect("ts");
                    got.push(
                        rates
                            .get_rate_for_country_on_date(country, ts, RATE_STANDARD)
                            .await
                            .expect("rate"),
                    );
                }
                let exp_vals: Vec<f64> = exp
                    .as_array()
                    .expect("arr")
                    .iter()
                    .map(|v| v.as_f64().expect("f64"))
                    .collect();
                assert_eq!(got, exp_vals, "case {id}");
            }
            "rates.cache_roundtrip" => {
                let dir = tempfile::tempdir().expect("tempdir");
                let path = dir.path().join("rates.json");
                let client1 = StaticRatesClient::with_table(sample_rates_table());
                let r1 = Rates::builder()
                    .client(client1.clone())
                    .file_cache(&path)
                    .refresh_interval(Duration::from_secs(3600))
                    .build();
                let first = r1
                    .get_rate_for_country_on_date(
                        "NL",
                        date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                        RATE_STANDARD,
                    )
                    .await
                    .expect("first");

                let client2 = StaticRatesClient::with_table(sample_rates_table());
                let r2 = Rates::builder()
                    .client(client2.clone())
                    .file_cache(&path)
                    .refresh_interval(Duration::from_secs(3600))
                    .build();
                let second = r2
                    .get_rate_for_country_on_date(
                        "NL",
                        date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                        "reduced",
                    )
                    .await
                    .expect("second");

                let leftover_tmp = fs::read_dir(dir.path())
                    .expect("read_dir")
                    .filter_map(Result::ok)
                    .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
                    .count();
                let cached_json: Value =
                    serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");

                assert_eq!(first, exp["first_standard"].as_f64().expect("f"), "case {id}");
                assert_eq!(second, exp["second_reduced"].as_f64().expect("s"), "case {id}");
                assert_eq!(
                    client1.call_count(),
                    exp["first_fetch_calls"].as_u64().expect("c1"),
                    "case {id}"
                );
                assert_eq!(
                    client2.call_count(),
                    exp["second_fetch_calls"].as_u64().expect("c2"),
                    "case {id}"
                );
                assert_eq!(
                    leftover_tmp as u64,
                    exp["leftover_tmp_count"].as_u64().expect("tmp"),
                    "case {id}"
                );
                assert_eq!(
                    cached_json.get("NL").is_some(),
                    exp["cached_has_nl"].as_bool().expect("nl"),
                    "case {id}"
                );
            }
            "rates.cache_unreadable" => {
                let dir = tempfile::tempdir().expect("tempdir");
                let path = dir.path().join("unreadable.json");
                fs::write(&path, case["contents"].as_str().expect("contents")).expect("write");
                let client = StaticRatesClient::with_table(sample_rates_table());
                let r = Rates::builder()
                    .client(client.clone())
                    .file_cache(&path)
                    .refresh_interval(Duration::from_secs(3600))
                    .build();
                let rate = r
                    .get_rate_for_country_on_date(
                        "NL",
                        date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                        RATE_STANDARD,
                    )
                    .await
                    .expect("rate");
                let rewritten: Value =
                    serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
                assert_eq!(rate, exp["rate"].as_f64().expect("rate"), "case {id}");
                assert_eq!(
                    client.call_count(),
                    exp["fetch_calls"].as_u64().expect("calls"),
                    "case {id}"
                );
                assert_eq!(
                    rewritten.get("NL").is_some(),
                    exp["rewritten_is_valid_json"].as_bool().expect("rewritten"),
                    "case {id}"
                );
            }
            "rates.cache_stale_fallback" => {
                let dir = tempfile::tempdir().expect("tempdir");
                let path = dir.path().join("stale.json");
                let client1 = StaticRatesClient::with_table(sample_rates_table());
                let r1 = Rates::builder()
                    .client(client1)
                    .file_cache(&path)
                    .refresh_interval(Duration::from_secs(3600))
                    .build();
                r1.get_rate_for_country_on_date(
                    "NL",
                    date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                    RATE_STANDARD,
                )
                .await
                .expect("seed cache");

                let failing = StaticRatesClient::failing("Service is down");
                let r2 = Rates::builder()
                    .client(failing.clone())
                    .store(FileRatesStore::new(&path))
                    .refresh_interval(Duration::ZERO)
                    .build();
                let rate = r2
                    .get_rate_for_country_on_date(
                        "NL",
                        date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                        RATE_STANDARD,
                    )
                    .await
                    .expect("stale fallback");
                assert_eq!(rate, exp["value"].as_f64().expect("value"), "case {id}");
                assert_eq!(
                    failing.call_count(),
                    exp["remote_attempts"].as_u64().expect("att"),
                    "case {id}"
                );
            }
            "rates.cache_missing_client_error" => {
                let dir = tempfile::tempdir().expect("tempdir");
                let path = dir.path().join("missing.json");
                fs::write(&path, "foobar").expect("write");
                let failing = StaticRatesClient::failing("Service is down");
                let r = Rates::builder()
                    .client(failing)
                    .file_cache(&path)
                    .refresh_interval(Duration::from_secs(3600))
                    .build();
                let res = r
                    .get_rate_for_country_on_date(
                        "NL",
                        date_to_utc_midnight(date(2025, 1, 1)).expect("d"),
                        RATE_STANDARD,
                    )
                    .await;
                assert_eq!(exp["ok"].as_bool(), Some(false), "case {id}");
                assert!(matches!(res, Err(VatError::Client(_))), "case {id}: got {res:?}");
            }
            "rates.client_parse" => {
                let body = case["body"].as_str().expect("body");
                let res = parse_rates_response(body.as_bytes());
                if exp["ok"].as_bool().expect("ok") {
                    let parsed = res.expect("expected valid parse");
                    let exp_nl = &exp["data"]["NL"][0];
                    let got_nl = &parsed["NL"][0];
                    assert_eq!(
                        got_nl.effective_from(),
                        Timestamp::from_str(exp_nl["effective_from"].as_str().expect("ef")).expect("ts"),
                        "case {id}"
                    );
                    assert_eq!(got_nl.rate("standard").expect("std"), 21.0, "case {id}");
                    assert_eq!(got_nl.rate("reduced").expect("red"), 9.0, "case {id}");
                } else {
                    assert!(
                        matches!(res, Err(ClientError::MalformedResponse(_))),
                        "case {id}: expected MalformedResponse, got {res:?}"
                    );
                }
            }
            other => panic!("case {id}: unexpected fn {other}"),
        }
    }
}

#[tokio::test]
async fn conformance_rates_for_country_today() {
    // Verify default 12-hour refresh interval (43,200 seconds) matches PHP upstream.
    let default_rates = Rates::builder().build();
    assert_eq!(default_rates.refresh_interval(), Duration::from_secs(12 * 3600));

    // Verify exact UTC midnight selection (00:00:00Z, not +1h or -1h):
    // period 1 is effective at 2025-06-15T00:00:00Z (21.0), period 2 at 2025-06-15T00:00:01Z (25.0).
    let mut boundary_table = RatesTable::new();
    let midnight = date_to_utc_midnight(date(2025, 6, 15)).expect("midnight");
    let one_sec_after = Timestamp::from_second(midnight.as_second() + 1).expect("ts+1");
    boundary_table.insert(
        "NL".to_owned(),
        vec![
            Period::new(one_sec_after, BTreeMap::from([("standard".to_owned(), 25.0)])),
            Period::new(midnight, BTreeMap::from([("standard".to_owned(), 21.0)])),
        ],
    );
    // Clock at 14:30:00Z on 2025-06-15 must still look up 2025-06-15T00:00:00Z -> 21.0 (not 25.0).
    let afternoon = Timestamp::from_second(midnight.as_second() + 14 * 3600 + 1800).expect("pm");
    let boundary_rates = Rates::builder()
        .client(StaticRatesClient::with_table(boundary_table))
        .clock(FixedClock(afternoon))
        .build();
    assert_eq!(
        boundary_rates
            .get_standard_rate_for_country("NL")
            .await
            .expect("midnight exact"),
        21.0
    );

    let clock = FixedClock(midnight);
    let rates = Rates::builder()
        .client(StaticRatesClient::with_table(sample_rates_table()))
        .clock(clock)
        .build();
    assert_eq!(
        rates.get_standard_rate_for_country("NL").await.expect("std"),
        21.0
    );
    assert_eq!(
        rates.get_rate_for_country("NL", "reduced").await.expect("red"),
        9.0
    );
    assert_eq!(
        rates
            .get_rate_for_country("ES", "super_reduced")
            .await
            .expect("sr"),
        4.0
    );
}

#[tokio::test]
async fn conformance_rates_default_12h_refresh_boundary() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rates-12h.json");

    let t0 = date_to_utc_midnight(date(2025, 6, 15)).expect("t0");
    let c1 = StaticRatesClient::with_table(sample_rates_table());
    let r1 = Rates::builder()
        .client(c1.clone())
        .file_cache(&path)
        .clock(FixedClock(t0))
        .build();
    assert_eq!(r1.refresh_interval(), Duration::from_secs(43_200));
    r1.get_standard_rate_for_country("NL").await.expect("seed");
    assert_eq!(c1.call_count(), 1);

    // At 11h59m59s after file mtime, default refresh interval must still be a cache hit.
    let mtime_secs = fs::metadata(&path)
        .expect("meta")
        .modified()
        .expect("mtime")
        .duration_since(std::time::UNIX_EPOCH)
        .expect("epoch")
        .as_secs() as i64;
    let c_hit = StaticRatesClient::with_table(sample_rates_table());
    let r_hit = Rates::builder()
        .client(c_hit.clone())
        .file_cache(&path)
        .clock(FixedClock(
            Timestamp::from_second(mtime_secs + 43_199).expect("hit"),
        ))
        .build();
    r_hit.get_standard_rate_for_country("NL").await.expect("hit");
    assert_eq!(c_hit.call_count(), 0, "43199s must hit 12h file cache");

    // At 12h00m01s after file mtime, default refresh interval must trigger a refresh.
    let c_miss = StaticRatesClient::with_table(sample_rates_table());
    let r_miss = Rates::builder()
        .client(c_miss.clone())
        .file_cache(&path)
        .clock(FixedClock(
            Timestamp::from_second(mtime_secs + 43_201).expect("miss"),
        ))
        .build();
    r_miss.get_standard_rate_for_country("NL").await.expect("miss");
    assert_eq!(c_miss.call_count(), 1, "43201s must refresh 12h file cache");
}

#[tokio::test]
async fn conformance_geolocation() {
    let (cases, expected) = load_pair("geolocation");

    for case in cases {
        let id = case["id"].as_str().expect("id");
        let exp = &expected[id];
        match case["fn"].as_str().expect("fn") {
            "geolocation.construct" => {
                let res = match case["service"].as_str() {
                    None => {
                        let g = Geolocator::new();
                        if let Ok(ref geo) = g {
                            assert_eq!(
                                geo.service(),
                                Some(GeolocationService::Ip2c),
                                "case {id}: default geolocator must be ip2c.org"
                            );
                        }
                        g
                    }
                    Some(service) => Geolocator::from_service_name(service),
                };
                if exp["ok"].as_bool().expect("ok") {
                    assert!(res.is_ok(), "case {id}: expected Ok, got {res:?}");
                } else {
                    assert!(
                        matches!(res, Err(VatError::InvalidGeolocationService(_))),
                        "case {id}: expected InvalidGeolocationService, got {res:?}"
                    );
                }
            }
            "geolocation.empty_ip" => {
                let service = case["service"].as_str().expect("service");
                let geo = Geolocator::from_service_name(service).expect("geo");
                let got = geo.locate_ip_address("").await.expect("empty ip");
                assert_eq!(exp.as_str(), Some(""), "case {id}");
                assert_eq!(got, None, "case {id}: empty IP must return None");
            }
            other => panic!("case {id}: unexpected fn {other}"),
        }
    }
}
