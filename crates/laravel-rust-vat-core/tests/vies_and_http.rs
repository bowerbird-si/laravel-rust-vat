//! Unit and local loopback HTTP tests for VIES XML parsing, HTTP bounds, rates, geolocation,
//! and EU B2B reverse-charge rules. Never contacts live external services.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Duration;

use laravel_rust_vat_core::{
    ClientError, GeolocatorClient, HttpIp2CountryClient, HttpIp2cClient, HttpRatesClient, HttpViesClient,
    RatesClient, ViesClient, ViesError, build_check_vat_soap_envelope, is_eu_reverse_charge,
    parse_check_vat_soap_response, parse_check_vat_soap_response_with_limit, parse_ip2c_response,
    parse_ip2country_response,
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
    <checkVatResponse><valid>true</valid><name>&xxe;</name></checkVatResponse>
  </soap:Body>
</soap:Envelope>"#;

    let err = parse_check_vat_soap_response(xxe).expect_err("must reject DOCTYPE/XXE");
    assert!(matches!(err, ViesError::MalformedResponse(_)));
}

#[test]
fn vies_xml_rejects_missing_or_non_boolean_valid() {
    let missing = br#"<soap:Envelope><soap:Body><checkVatResponse><countryCode>NL</countryCode></checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(missing),
        Err(ViesError::MalformedResponse(_))
    ));

    let numeric = br#"<soap:Envelope><soap:Body><checkVatResponse><valid>1</valid></checkVatResponse></soap:Body></soap:Envelope>"#;
    assert!(matches!(
        parse_check_vat_soap_response(numeric),
        Err(ViesError::MalformedResponse(_))
    ));

    let duplicate = br#"<soap:Envelope><soap:Body><checkVatResponse><valid>false</valid><valid>true</valid></checkVatResponse></soap:Body></soap:Envelope>"#;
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
    let mut deep = String::from("<soap:Envelope><soap:Body>");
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
    let client = HttpViesClient::builder()
        .timeout(Duration::from_secs(7))
        .build()
        .expect("default https");
    assert_eq!(client.timeout(), Duration::from_secs(7));

    let err = HttpViesClient::builder()
        .endpoint("http://vies.example.test/checkVatService")
        .build()
        .expect_err("http must be rejected by default");
    assert!(matches!(err, ViesError::InvalidConfig(_)));
}

#[tokio::test]
async fn http_vies_client_handles_valid_faults_outages_and_bounds() {
    // 1. Valid 200 synthetic response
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
    let (url, _h) = spawn_one_shot_http(resp).await;
    let client = HttpViesClient::builder()
        .endpoint(url)
        .allow_insecure_http(true)
        .timeout(Duration::from_secs(5))
        .build()
        .expect("build");
    let info = client.get_info("DE", "000000000").await.expect("valid");
    assert!(info.valid);
    assert_eq!(info.name.as_deref(), Some("EXAMPLE SYNTHETIC GMBH"));

    // 2. HTTP 500 SOAP transient fault -> ServiceUnavailable (never valid!)
    let fault_body = "<soap:Envelope><soap:Body><soap:Fault><faultcode>soap:Server</faultcode><faultstring>MS_UNAVAILABLE</faultstring></soap:Fault></soap:Body></soap:Envelope>";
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
async fn geolocation_parsers_and_ip_validation() {
    assert_eq!(parse_ip2c_response("1;NL;NLD;Netherlands"), Some("NL".to_owned()));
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

    // Local mock HTTP test for ip2c and ip2country + injection rejection before HTTP call
    let ip2c_body = "1;NL;NLD;Netherlands";
    let ip2c_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        ip2c_body.len(),
        ip2c_body
    );
    let (url, handle) = spawn_one_shot_http(ip2c_resp).await;
    let ip2c = HttpIp2cClient::with_options(&url, Duration::from_secs(5), 1024, true).expect("ip2c");
    // Non-IP injection string must return Ok(None) WITHOUT touching the server!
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
fn eu_reverse_charge_rules() {
    assert!(is_eu_reverse_charge("NL", "DE", true));
    assert!(is_eu_reverse_charge("NL", "XI", true));
    assert!(!is_eu_reverse_charge("NL", "DE", false));
    assert!(!is_eu_reverse_charge("NL", "NL", true));
    assert!(!is_eu_reverse_charge("NL", "US", true));
    assert!(!is_eu_reverse_charge("GB", "DE", true));
    assert!(!is_eu_reverse_charge("nl", "de", true));
}
