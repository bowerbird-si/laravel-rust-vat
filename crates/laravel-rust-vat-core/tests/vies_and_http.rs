//! Unit and local loopback HTTP tests for VIES XML parsing, HTTP bounds, rates, geolocation,
//! file-cache safety, stale-fallback recovery, and EU B2B reverse-charge rules.
//! Never contacts live external services.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use jiff::civil::date;
use laravel_rust_vat_core::{
    ClientError, Clock, DEFAULT_VIES_TIMEOUT, FileRatesStore, FixedClock, GeolocatorClient,
    HttpIp2CountryClient, HttpIp2cClient, HttpRatesClient, HttpViesClient, MemoryRatesStore, Period,
    RATE_STANDARD, Rates, RatesClient, RatesStore, RatesTable, StaticRatesClient, VatError, ViesClient,
    ViesError, build_check_vat_soap_envelope, date_to_utc_midnight, is_eu_reverse_charge,
    parse_check_vat_soap_response, parse_check_vat_soap_response_with_limit, parse_ip2c_response,
    parse_ip2country_response, vat_prefix_to_country_code,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_one_shot_http(raw_response: String) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let handle = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let mut req_buf = vec![0u8; 4096];
        let n = stream.read(&mut req_buf).await.unwrap_or(0);
        let req = String::from_utf8_lossy(&req_buf[..n]).into_owned();
        let _ = stream.write_all(raw_response.as_bytes()).await;
        let _ = stream.shutdown().await;
        req
    });
    (format!("http://{addr}"), handle)
}

#[test]
fn vies_xml_rejects_doctype_and_xxe() {
    let xxe = br#"<?xml version="1.0"?>
<!DOCTYPE foo [ <!ENTITY xxe SYSTEM "file:///etc/passwd"> ]>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">
  <soap:Body>
    <ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types">
      <ns2:countryCode>NL</ns2:countryCode>
      <ns2:vatNumber>000000000B00</ns2:vatNumber>
      <ns2:valid>true</ns2:valid>
      <ns2:name>&xxe;</ns2:name>
    </ns2:checkVatResponse>
  </soap:Body>
</soap:Envelope>"#;

    let err = parse_check_vat_soap_response(xxe).expect_err("must reject DOCTYPE/XXE");
    assert!(matches!(err, ViesError::MalformedResponse(_)));
}

#[test]
fn vies_xml_enforces_namespaces_and_strict_structure() {
    // Missing SOAP namespace declaration
    let undeclared = br#"<soap:Envelope><soap:Body><checkVatResponse><countryCode>NL</countryCode><vatNumber>000000000B00</vatNumber><valid>true</valid></checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(undeclared),
        Err(ViesError::MalformedResponse(_))
    ));

    // Wrong SOAP namespace
    let wrong_soap_ns = br#"<soap:Envelope xmlns:soap="https://evil.example/soap"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>true</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(wrong_soap_ns),
        Err(ViesError::MalformedResponse(_))
    ));

    // Wrong VIES payload namespace
    let wrong_vies_ns = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:other:ns"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>true</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(wrong_vies_ns),
        Err(ViesError::MalformedResponse(_))
    ));

    // Unexpected child element inside <valid>
    let split_valid = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>tr<x/>ue</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(split_valid),
        Err(ViesError::MalformedResponse(_))
    ));

    // Duplicate Body elements
    let dup_body = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body/><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>true</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(dup_body),
        Err(ViesError::MalformedResponse(_))
    ));

    // Missing countryCode / vatNumber
    let missing_id = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:valid>true</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(missing_id),
        Err(ViesError::MalformedResponse(_))
    ));
}

#[test]
fn vies_xml_rejects_missing_or_non_boolean_valid() {
    let missing = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(missing),
        Err(ViesError::MalformedResponse(_))
    ));

    let non_boolean = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>yes</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(non_boolean),
        Err(ViesError::MalformedResponse(_))
    ));

    let duplicate = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>false</ns2:valid><ns2:valid>true</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(duplicate),
        Err(ViesError::MalformedResponse(_))
    ));
}

#[test]
fn vies_xml_parses_entities_and_cdata_without_recursion() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<env:Envelope xmlns:env="http://schemas.xmlsoap.org/soap/envelope/">
  <env:Body>
    <ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types">
      <ns2:countryCode>NL</ns2:countryCode>
      <ns2:vatNumber>000000000B00</ns2:vatNumber>
      <ns2:requestDate>2026-01-15+01:00</ns2:requestDate>
      <ns2:valid>true</ns2:valid>
      <ns2:name>EXAMPLE &amp; CO &#x26; TEST</ns2:name>
      <ns2:address><![CDATA[1 EXAMPLE STREET & SUITE 2]]></ns2:address>
    </ns2:checkVatResponse>
  </env:Body>
</env:Envelope>"#;

    let resp = parse_check_vat_soap_response(xml).expect("parse synthetic soap");
    assert!(resp.valid);
    assert_eq!(resp.country_code, "NL");
    assert_eq!(resp.vat_number, "000000000B00");
    assert_eq!(resp.name.as_deref(), Some("EXAMPLE & CO & TEST"));
    assert_eq!(resp.address.as_deref(), Some("1 EXAMPLE STREET & SUITE 2"));
}

#[test]
fn vies_xml_rejects_excessive_nesting_and_size_limit() {
    let mut deep =
        String::from("<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body>");
    for _ in 0..40 {
        deep.push_str("<a>");
    }
    for _ in 0..40 {
        deep.push_str("</a>");
    }
    deep.push_str("</soap:Body></soap:Envelope>");
    assert!(matches!(
        parse_check_vat_soap_response(deep.as_bytes()),
        Err(ViesError::MalformedResponse(_))
    ));

    let small_limit = parse_check_vat_soap_response_with_limit(b"<soap:Envelope/>", 4);
    assert!(matches!(
        small_limit,
        Err(ViesError::ResponseTooLarge { limit: 4 })
    ));
}

#[test]
fn vies_soap_envelope_rejects_xml_injection_inputs() {
    assert!(build_check_vat_soap_envelope("NL", "000000000B00").is_ok());
    assert!(matches!(
        build_check_vat_soap_envelope("N<", "000000000B00"),
        Err(ViesError::InvalidInput(_))
    ));
    assert!(matches!(
        build_check_vat_soap_envelope("NL", "000000000B00</urn:vatNumber>"),
        Err(ViesError::InvalidInput(_))
    ));
}

#[test]
fn vies_client_enforces_https_by_default_and_stores_timeout() {
    // Default timeout must match PHP's 10 seconds exactly.
    let default_client = HttpViesClient::builder().build().expect("default https");
    assert_eq!(default_client.timeout(), DEFAULT_VIES_TIMEOUT);
    assert_eq!(default_client.timeout(), Duration::from_secs(10));

    let custom_client = HttpViesClient::builder()
        .timeout(Duration::from_secs(7))
        .build()
        .expect("custom https");
    assert_eq!(custom_client.timeout(), Duration::from_secs(7));

    let err = HttpViesClient::builder()
        .endpoint("http://vies.example.test/checkVatService")
        .build()
        .expect_err("http must be rejected by default");
    assert!(matches!(err, ViesError::InvalidConfig(_)));
}

#[tokio::test]
async fn http_vies_client_handles_valid_faults_outages_identity_and_bounds() {
    // 1. Valid 200 synthetic response matching requested identity
    let body = concat!(
        "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\">",
        "<soap:Body><ns2:checkVatResponse xmlns:ns2=\"urn:ec.europa.eu:taxud:vies:services:checkVat:types\">",
        "<ns2:countryCode>DE</ns2:countryCode><ns2:vatNumber>000000000</ns2:vatNumber>",
        "<ns2:valid>true</ns2:valid><ns2:name>EXAMPLE SYNTHETIC GMBH</ns2:name>",
        "</ns2:checkVatResponse></soap:Body></soap:Envelope>"
    );
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let (url, _h) = spawn_one_shot_http(resp.clone()).await;
    let client = HttpViesClient::builder()
        .endpoint(url)
        .allow_insecure_http(true)
        .timeout(Duration::from_secs(5))
        .build()
        .expect("build");
    let info = client.get_info("DE", "000000000").await.expect("valid");
    assert!(info.valid);
    assert_eq!(info.name.as_deref(), Some("EXAMPLE SYNTHETIC GMBH"));

    // 1b. Positive 200 reply for DE000000000 MUST be rejected when querying NL000000000B00!
    let (url_mismatch, _hm) = spawn_one_shot_http(resp).await;
    let client_mismatch = HttpViesClient::builder()
        .endpoint(url_mismatch)
        .allow_insecure_http(true)
        .build()
        .expect("build mismatch");
    let err_mismatch = client_mismatch
        .check_vat("NL", "000000000B00")
        .await
        .expect_err("mismatched trader identity must fail closed");
    assert!(matches!(err_mismatch, ViesError::MalformedResponse(_)));

    // 2. HTTP 500 SOAP transient fault -> ServiceUnavailable (never valid!)
    let fault_body = "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><soap:Fault><faultcode>soap:Server</faultcode><faultstring>MS_UNAVAILABLE</faultstring></soap:Fault></soap:Body></soap:Envelope>";
    let fault_resp = format!(
        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        fault_body.len(),
        fault_body
    );
    let (url2, _h2) = spawn_one_shot_http(fault_resp).await;
    let client2 = HttpViesClient::builder()
        .endpoint(url2)
        .allow_insecure_http(true)
        .build()
        .expect("build2");
    let err2 = client2
        .check_vat("DE", "000000000")
        .await
        .expect_err("must fail closed");
    assert!(err2.is_unavailable(), "expected unavailable, got {err2:?}");

    // 3. HTTP 500 with spoofed <valid>true</valid> MUST be rejected!
    let spoof_resp = format!(
        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let (url3, _h3) = spawn_one_shot_http(spoof_resp).await;
    let client3 = HttpViesClient::builder()
        .endpoint(url3)
        .allow_insecure_http(true)
        .build()
        .expect("build3");
    let err3 = client3
        .check_vat("DE", "000000000")
        .await
        .expect_err("HTTP 500 must never be accepted as valid");
    assert!(matches!(
        err3,
        ViesError::Http {
            status: Some(500),
            ..
        }
    ));

    // 4. HTTP 503 plain text outage -> ServiceUnavailable
    let out_resp =
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndown".to_owned();
    let (url4, _h4) = spawn_one_shot_http(out_resp).await;
    let client4 = HttpViesClient::builder()
        .endpoint(url4)
        .allow_insecure_http(true)
        .build()
        .expect("build4");
    let err4 = client4.check_vat("DE", "000000000").await.expect_err("503");
    assert!(err4.is_unavailable());

    // 5. Response size cap enforced
    let big_body = "x".repeat(512);
    let big_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        big_body.len(),
        big_body
    );
    let (url5, _h5) = spawn_one_shot_http(big_resp).await;
    let client5 = HttpViesClient::builder()
        .endpoint(url5)
        .allow_insecure_http(true)
        .max_response_bytes(64)
        .build()
        .expect("build5");
    let err5 = client5.check_vat("DE", "000000000").await.expect_err("too big");
    assert!(matches!(err5, ViesError::ResponseTooLarge { limit: 64 }));
}

#[tokio::test]
async fn http_rates_client_fetches_and_enforces_bounds() {
    let body =
        r#"{"items":{"NL":[{"effective_from":"2019-01-01","rates":{"standard":21.0,"reduced":9.0}}]}}"#;
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let (url, _h) = spawn_one_shot_http(resp).await;
    let client = HttpRatesClient::builder()
        .url(format!("{url}/vat-rates.json"))
        .allow_insecure_http(true)
        .build()
        .expect("build");
    let table = client.fetch().await.expect("fetch");
    assert_eq!(table["NL"][0].rate("standard").expect("std"), 21.0);

    // Terminal 3xx body MUST be rejected
    let redir_resp = format!(
        "HTTP/1.1 302 Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let (url_r, _hr) = spawn_one_shot_http(redir_resp).await;
    let client_r = HttpRatesClient::builder()
        .url(format!("{url_r}/vat-rates.json"))
        .allow_insecure_http(true)
        .build()
        .expect("build_r");
    assert!(matches!(
        client_r.fetch().await,
        Err(ClientError::Http {
            status: Some(302),
            ..
        })
    ));

    // Oversized body rejected
    let big_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let (url2, _h2) = spawn_one_shot_http(big_resp).await;
    let client2 = HttpRatesClient::builder()
        .url(format!("{url2}/vat-rates.json"))
        .allow_insecure_http(true)
        .max_response_bytes(16)
        .build()
        .expect("build2");
    assert!(matches!(
        client2.fetch().await,
        Err(ClientError::ResponseTooLarge { limit: 16 })
    ));
}

#[tokio::test]
async fn rates_stale_fallback_recovers_and_enforces_stale_ttl() {
    struct SharedClock(Arc<Mutex<Timestamp>>);
    impl Clock for SharedClock {
        fn now(&self) -> Timestamp {
            *self.0.lock().expect("clock")
        }
    }

    let mut table_v1 = RatesTable::new();
    table_v1.insert(
        "NL".to_owned(),
        vec![
            Period::from_date(date(2019, 1, 1), BTreeMap::from([("standard".to_owned(), 21.0)])).expect("p1"),
        ],
    );
    let mut table_v2 = RatesTable::new();
    table_v2.insert(
        "NL".to_owned(),
        vec![
            Period::from_date(date(2019, 1, 1), BTreeMap::from([("standard".to_owned(), 22.0)])).expect("p2"),
        ],
    );

    let t0 = Timestamp::from_str("2025-01-01T00:00:00Z").expect("t0");
    let clock = Arc::new(Mutex::new(t0));
    let store = MemoryRatesStore::new();
    store.save(&table_v1, t0).await.expect("seed");

    let client = StaticRatesClient::failing("outage");
    let rates = Rates::builder()
        .client(client.clone())
        .store(store)
        .clock(SharedClock(clock.clone()))
        .refresh_interval(Duration::from_secs(3600))
        .stale_ttl(Duration::from_secs(24 * 3600))
        .build();

    let query_dt = date_to_utc_midnight(date(2025, 1, 1)).expect("q");

    // 2h later: cache expired, remote fails -> stale fallback serves 21.0
    *clock.lock().expect("clock") = Timestamp::from_str("2025-01-01T02:00:00Z").expect("t2");
    assert_eq!(
        rates
            .get_rate_for_country_on_date("NL", query_dt, RATE_STANDARD)
            .await
            .expect("stale"),
        21.0
    );
    assert_eq!(client.call_count(), 1);

    // 4h later: upstream recovers with 22.0 -> singleton MUST recover and NOT stay pinned at 21.0!
    client.set_table(table_v2);
    *clock.lock().expect("clock") = Timestamp::from_str("2025-01-01T04:00:00Z").expect("t4");
    assert_eq!(
        rates
            .get_rate_for_country_on_date("NL", query_dt, RATE_STANDARD)
            .await
            .expect("recovered"),
        22.0
    );
    assert_eq!(client.call_count(), 2);

    // At 23h30m after t4 (within 24h stale_ttl) with outage: stale fallback serves 22.0 and records last_attempt_at.
    client.set_failing("prolonged outage");
    *clock.lock().expect("clock") = Timestamp::from_str("2025-01-02T03:30:00Z").expect("t23h30");
    assert_eq!(
        rates
            .get_rate_for_country_on_date("NL", query_dt, RATE_STANDARD)
            .await
            .expect("stale within ttl"),
        22.0
    );

    // 31 minutes later: only 31m since last_attempt_at (< 1h refresh_interval), but 24h01m since
    // fetched_at (> 24h stale_ttl) -> stale fast-path MUST NOT serve past stale_ttl!
    *clock.lock().expect("clock") = Timestamp::from_str("2025-01-02T04:01:00Z").expect("t24h01");
    assert!(
        matches!(
            rates
                .get_rate_for_country_on_date("NL", query_dt, RATE_STANDARD)
                .await,
            Err(VatError::Client(_))
        ),
        "stale fast-path must never serve past stale_ttl even when last_attempt_at is recent"
    );

    // Implausibly future fetched_at (+2h ahead of clock) must NOT suppress refresh or bypass stale_ttl.
    let future_store = MemoryRatesStore::new();
    let future_ts = Timestamp::from_str("2025-01-01T02:00:00Z").expect("future");
    future_store
        .save(&table_v1, future_ts)
        .await
        .expect("save future");
    let future_client = StaticRatesClient::failing("down");
    let future_rates = Rates::builder()
        .client(future_client.clone())
        .store(future_store)
        .clock(FixedClock(t0))
        .refresh_interval(Duration::from_secs(3600))
        .stale_ttl(Duration::from_secs(24 * 3600))
        .build();
    assert!(
        matches!(
            future_rates
                .get_rate_for_country_on_date("NL", query_dt, RATE_STANDARD)
                .await,
            Err(VatError::Client(_))
        ),
        "future-dated cache timestamp must not be treated as fresh or within stale_ttl"
    );
    assert_eq!(future_client.call_count(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn file_rates_store_refuses_symlinks_and_sets_restrictive_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir().expect("tempdir");
    let real_file = dir.path().join("real.json");
    let link_file = dir.path().join("link.json");

    let mut table = RatesTable::new();
    table.insert(
        "NL".to_owned(),
        vec![
            Period::from_date(date(2019, 1, 1), BTreeMap::from([("standard".to_owned(), 21.0)])).expect("p"),
        ],
    );

    let real_store = FileRatesStore::new(&real_file);
    real_store.save(&table, Timestamp::now()).await.expect("save");
    let mode = std::fs::metadata(&real_file).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "cache file must be created with 0600 mode");

    symlink(&real_file, &link_file).expect("symlink");
    let link_store = FileRatesStore::new(&link_file);
    assert!(
        link_store.load().await.expect("load").is_none(),
        "symlink cache path must be refused"
    );
}

#[tokio::test]
async fn geolocation_parsers_and_ip_validation() {
    assert_eq!(parse_ip2c_response("1;NL;NLD;Netherlands"), Some("NL".to_owned()));
    assert_eq!(parse_ip2c_response("0;NL;NLD;Netherlands"), None); // status != 1 rejected!
    assert_eq!(parse_ip2c_response("2;NL;NLD;Netherlands"), None); // status != 1 rejected!
    assert_eq!(parse_ip2c_response("0;ZZ;ZZZ;Reserved"), None);
    assert_eq!(parse_ip2c_response("onlyonefield"), None);
    assert_eq!(parse_ip2c_response(""), None);

    assert_eq!(
        parse_ip2country_response(br#"{"countryCode":"DE","countryName":"Germany"}"#),
        Some("DE".to_owned())
    );
    assert_eq!(parse_ip2country_response(br#"{"countryCode":""}"#), None);
    assert_eq!(parse_ip2country_response(br#"{"countryCode":"ZZ"}"#), None);
    assert_eq!(parse_ip2country_response(br#"{"countryCode":123}"#), None);

    let ip2c_body = "1;NL;NLD;Netherlands";
    let ip2c_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        ip2c_body.len(),
        ip2c_body
    );
    let (url, handle) = spawn_one_shot_http(ip2c_resp).await;
    let ip2c = HttpIp2cClient::with_options(&url, Duration::from_secs(5), 1024, true).expect("ip2c");
    assert_eq!(ip2c.locate_ip_address("../../admin?x=1").await.expect("ok"), None);
    assert_eq!(
        ip2c.locate_ip_address("192.0.2.1").await.expect("ok"),
        Some("NL".to_owned())
    );
    let req = handle.await.expect("req");
    assert!(
        req.starts_with("GET /192.0.2.1 "),
        "unexpected request line: {req}"
    );

    let ip2country_body = r#"{"countryCode":"BE"}"#;
    let ip2country_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        ip2country_body.len(),
        ip2country_body
    );
    let (url2, handle2) = spawn_one_shot_http(ip2country_resp).await;
    let ip2country =
        HttpIp2CountryClient::with_options(&url2, Duration::from_secs(5), 1024, true).expect("ip2country");
    assert_eq!(
        ip2country
            .locate_ip_address("192.0.2.1&evil=1")
            .await
            .expect("ok"),
        None
    );
    assert_eq!(
        ip2country.locate_ip_address("192.0.2.1").await.expect("ok"),
        Some("BE".to_owned())
    );
    let req2 = handle2.await.expect("req2");
    assert!(
        req2.starts_with("GET /ip?192.0.2.1 "),
        "unexpected request line: {req2}"
    );
}

#[test]
fn eu_reverse_charge_rules_respect_eu_vat_directive_scope() {
    assert!(is_eu_reverse_charge("NL", "DE", true));
    assert!(is_eu_reverse_charge("NL", "GR", true));
    assert_eq!(vat_prefix_to_country_code("EL"), "GR");
    assert!(!is_eu_reverse_charge("NL", "DE", false));
    assert!(!is_eu_reverse_charge("NL", "NL", true));
    assert!(!is_eu_reverse_charge("NL", "US", true));
    assert!(!is_eu_reverse_charge("GB", "DE", true));
    // Excluded from EU VAT Directive territorial scope or goods-only (XI)
    assert!(!is_eu_reverse_charge("NL", "AX", true));
    assert!(!is_eu_reverse_charge("NL", "GF", true));
    assert!(!is_eu_reverse_charge("NL", "XI", true));
    assert!(!is_eu_reverse_charge("nl", "de", true));
}

#[test]
fn vies_xml_parser_accepts_xsd_boolean_1_and_0_and_rejects_other_values() {
    let wrap = |val: &str| {
        format!(
            concat!(
                r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/">"#,
                r#"<soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types">"#,
                r#"<ns2:countryCode>NL</ns2:countryCode>"#,
                r#"<ns2:vatNumber>000000000B00</ns2:vatNumber>"#,
                r#"<ns2:valid>{val}</ns2:valid>"#,
                r#"</ns2:checkVatResponse></soap:Body></soap:Envelope>"#
            ),
            val = val
        )
    };
    assert!(
        parse_check_vat_soap_response(wrap("1").as_bytes())
            .expect("1")
            .valid
    );
    assert!(
        !parse_check_vat_soap_response(wrap("0").as_bytes())
            .expect("0")
            .valid
    );
    assert!(
        parse_check_vat_soap_response(wrap("true").as_bytes())
            .expect("true")
            .valid
    );
    assert!(
        !parse_check_vat_soap_response(wrap("false").as_bytes())
            .expect("false")
            .valid
    );
    assert!(parse_check_vat_soap_response(wrap("TRUE").as_bytes()).is_err());
    assert!(parse_check_vat_soap_response(wrap("2").as_bytes()).is_err());
    assert!(parse_check_vat_soap_response(wrap("yes").as_bytes()).is_err());
    assert!(parse_check_vat_soap_response(wrap("tr<!--split-->ue").as_bytes()).is_err());
    // XML whitespace (space, tab, CR, LF) is allowed; Unicode non-XML whitespace (NBSP) is rejected.
    assert!(
        parse_check_vat_soap_response(wrap(" \t\r\ntrue ").as_bytes())
            .expect("xml ws")
            .valid
    );
    assert!(parse_check_vat_soap_response(wrap("\u{00A0}true").as_bytes()).is_err());

    // Unqualified child elements inside checkVatResponse must be rejected (WSDL elementFormDefault=qualified).
    let unqualified_valid = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><valid>true</valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(parse_check_vat_soap_response(unqualified_valid).is_err());

    // Mandatory SOAP header (mustUnderstand="1"), duplicate Header, and trailing Header after Body must be rejected.
    let mandatory_hdr = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Header><x:Req xmlns:x="urn:example" soap:mustUnderstand="1"/></soap:Header><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>true</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(parse_check_vat_soap_response(mandatory_hdr).is_err());

    let dup_hdr = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Header/><soap:Header/><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>true</ns2:valid></ns2:checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(parse_check_vat_soap_response(dup_hdr).is_err());

    let trailing_hdr = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ns2:checkVatResponse xmlns:ns2="urn:ec.europa.eu:taxud:vies:services:checkVat:types"><ns2:countryCode>NL</ns2:countryCode><ns2:vatNumber>000000000B00</ns2:vatNumber><ns2:valid>true</ns2:valid></ns2:checkVatResponse></soap:Body><soap:Header/></soap:Envelope>"#;
    assert!(parse_check_vat_soap_response(trailing_hdr).is_err());

    // Error Display sanitization strips Unicode line/paragraph separators and bounds length strictly.
    let noisy = format!("line1\u{2028}line2\u{2029}{}", "x".repeat(200));
    let rendered = VatError::InvalidCountryCode(noisy).to_string();
    assert!(!rendered.contains('\n') && !rendered.contains('\u{2028}') && !rendered.contains('\u{2029}'));
    let detail = rendered.strip_prefix("invalid country code ").expect("prefix");
    assert!(
        detail.len() <= 128,
        "sanitized detail exceeded 128 bytes: {}",
        detail.len()
    );
}
