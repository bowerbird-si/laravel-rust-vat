//! Synthetic test data invariant scan.
//!
//! Ensures every valid-format VAT number anywhere in the repository (conformance cases/fixtures,
//! Rust source, tests, docs, README, and fuzz corpora) — including spaced DK/XI forms and split
//! `(country, number)` / `(countryCode, vatNumber)` pairs in JSON and XML — is provably
//! unassignable to a real company.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use laravel_rust_vat_core::validate_vat_number_format;
use serde_json::Value;

/// Documented allowlist of provably unassignable valid-format VAT numbers:
/// - All-zero numeric bodies (cannot be issued by any EU member state tax authority)
/// - `BE1000000000`: fails Belgian Mod 97 check digit (`97 - (10000000 % 97) = 29 != 00`)
/// - `XIAA000`: outside HMRC's `GD001-GD499` and `HA500-HA999` 5-character ranges
const ALLOWED_SYNTHETIC_VATS: &[&str] = &[
    "ATU00000000",
    "BE0000000000",
    "BE1000000000",
    "BG000000000",
    "BG0000000000",
    "CY00000000A",
    "CZ00000000",
    "CZ000000000",
    "CZ0000000000",
    "DE000000000",
    "DK00000000",
    "DK00 00 00 00",
    "EE000000000",
    "EL000000000",
    "ESA0000000A",
    "ES00000000A",
    "ESA00000000",
    "EU000000000",
    "FI00000000",
    "FR00000000000",
    "FRA0000000000",
    "FRAA000000000",
    "FR0A000000000",
    "HR00000000000",
    "HU00000000",
    "IE0000000A",
    "IE0000000AA",
    "IE0A00000A",
    "IT00000000000",
    "LT000000000",
    "LT000000000000",
    "LU00000000",
    "LV00000000000",
    "MT00000000",
    "NL000000000B00",
    "PL0000000000",
    "PT000000000",
    "RO00",
    "RO0000000000",
    "SE000000000000",
    "SI00000000",
    "SK0000000000",
    "XI000000000",
    "XI000 0000 00",
    "XI000000000000",
    "XI000 0000 00 000",
    "XIAA000",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).expect("read directory");
    for entry in entries {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(
            name.as_ref(),
            ".git" | "target" | "vendor" | ".agents" | ".claude" | "Cargo.lock" | "composer.lock"
        ) {
            continue;
        }
        if path.is_dir() {
            collect_files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

fn is_text_file(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(
        ext,
        "" | "rs" | "toml" | "md" | "json" | "php" | "sh" | "yml" | "yaml" | "txt" | "xml"
    )
}

fn extract_vat_candidates(text: &str) -> Vec<String> {
    let mut candidates = Vec::new();

    // 1. Contiguous alphanumeric tokens
    for token in text.split(|c: char| !c.is_ascii_alphanumeric()) {
        if (4..=16).contains(&token.len()) && token.as_bytes()[..2].iter().all(u8::is_ascii_alphabetic) {
            let upper = token.to_ascii_uppercase();
            if validate_vat_number_format(&upper) {
                candidates.push(upper);
            }
        }
    }

    // 2. Spaced DK (`DK\d{2} \d{2} \d{2} \d{2}`) and XI (`XI\d{3} \d{4} \d{2}( \d{3})?`) forms
    let bytes = text.as_bytes();
    for i in 0..bytes.len() {
        if i + 2 > bytes.len() {
            break;
        }
        let prefix_is_spaced_country = (bytes[i].eq_ignore_ascii_case(&b'D')
            && bytes[i + 1].eq_ignore_ascii_case(&b'K'))
            || (bytes[i].eq_ignore_ascii_case(&b'X') && bytes[i + 1].eq_ignore_ascii_case(&b'I'));
        if !prefix_is_spaced_country {
            continue;
        }
        if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        // Scan up to 17 bytes for longest ASCII alnum/space run
        let mut end = i + 2;
        while end < bytes.len() && end - i < 18 && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b' ')
        {
            end += 1;
        }
        // Check trimmed prefixes of that run that contain a space
        for cand_end in (i + 6..=end).rev() {
            let slice = &text[i..cand_end];
            if !slice.contains(' ') {
                continue;
            }
            if cand_end < bytes.len() && bytes[cand_end].is_ascii_alphanumeric() {
                continue;
            }
            let upper = slice.to_ascii_uppercase();
            if validate_vat_number_format(&upper) {
                candidates.push(upper);
                break;
            }
        }
    }

    // 3. Structural XML scan for sibling <*:countryCode> + <*:vatNumber> in ANY order
    //    with XML character/entity decoding.
    extract_xml_vat_pairs(text, &mut candidates);

    candidates
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
        } else {
            out.push('&');
            out.push_str(entity);
            out.push(';');
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn extract_xml_vat_pairs_from_doc(doc: &roxmltree::Document<'_>, out: &mut Vec<String>) {
    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        let mut ccs = Vec::new();
        let mut nums = Vec::new();
        for child in node.children().filter(roxmltree::Node::is_element) {
            let local = child.tag_name().name();
            if local.eq_ignore_ascii_case("countryCode") {
                let text: String = child.children().filter_map(|c| c.text()).collect();
                ccs.push(text.trim().to_ascii_uppercase());
            } else if local.eq_ignore_ascii_case("vatNumber") {
                let text: String = child.children().filter_map(|c| c.text()).collect();
                nums.push(text.trim().to_ascii_uppercase());
            }
        }
        for cc in &ccs {
            for num in &nums {
                let combined = format!("{cc}{num}");
                if validate_vat_number_format(&combined) {
                    out.push(combined);
                }
            }
        }
    }
}

fn extract_xml_vat_pairs(text: &str, out: &mut Vec<String>) {
    // Try parsing the entire file directly as XML (handles fuzz corpora and standalone XML fixtures).
    if let Ok(doc) = roxmltree::Document::parse(text) {
        extract_xml_vat_pairs_from_doc(&doc, out);
    }

    // Also scan embedded XML fragments (e.g. inside Rust/Markdown/PHP files) by finding every
    // <...:Envelope>...</...:Envelope> or <...:checkVatResponse>...</...:checkVatResponse> block,
    // plus order-independent decoded sibling-tag extraction for partial fragments.
    let lower = text.to_ascii_lowercase();
    let mut tags: Vec<(usize, bool, String)> = Vec::new();
    let mut idx = 0;
    while idx < lower.len() {
        let next_cc = lower[idx..]
            .find("countrycode>")
            .map(|p| (idx + p, true, "countrycode>".len()));
        let next_num = lower[idx..]
            .find("vatnumber>")
            .map(|p| (idx + p, false, "vatnumber>".len()));
        let next = match (next_cc, next_num) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some((pos, is_cc, tag_len)) = next else {
            break;
        };
        // Skip closing tags (`</...countryCode>`).
        let is_closing = text[..pos]
            .rfind('<')
            .is_some_and(|lt| text[lt..pos].starts_with("</"));
        let val_start = pos + tag_len;
        if !is_closing && let Some(end_rel) = text[val_start..].find('<') {
            let decoded = decode_xml_entities(&text[val_start..val_start + end_rel]);
            let trimmed = decoded.trim().to_ascii_uppercase();
            if !trimmed.is_empty() {
                tags.push((pos, is_cc, trimmed));
            }
            idx = val_start + end_rel;
        } else {
            idx = val_start;
        }
    }

    // Pair every countryCode with any vatNumber within a nearby 512-byte XML sibling window
    // in either order (countryCode before vatNumber OR vatNumber before countryCode).
    for (pos_a, is_cc_a, val_a) in &tags {
        if !*is_cc_a {
            continue;
        }
        for (pos_b, is_cc_b, val_b) in &tags {
            if *is_cc_b || pos_a.abs_diff(*pos_b) > 512 {
                continue;
            }
            let combined = format!("{val_a}{val_b}");
            if validate_vat_number_format(&combined) {
                out.push(combined);
            }
        }
    }
}

#[test]
fn scanner_catches_spaced_reversed_and_xml_encoded_vat_numbers() {
    // Construct synthetic probes dynamically so this test file itself contains no literal
    // non-allowlisted VAT strings.
    let probe_dk = ["DK00", " 00", " 00", " 01"].concat();
    assert!(extract_vat_candidates(&probe_dk).contains(&probe_dk));

    let reversed_xml = [
        "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\">",
        "<soap:Body><ns2:checkVatResponse xmlns:ns2=\"urn:ec.europa.eu:taxud:vies:services:checkVat:types\">",
        "<ns2:vatNumber>&#49;00000000",
        "1</ns2:vatNumber>",
        "<ns2:countryCode>BE</ns2:countryCode>",
        "</ns2:checkVatResponse></soap:Body></soap:Envelope>",
    ]
    .concat();
    let expected_be = ["BE", "100000000", "1"].concat();
    assert!(
        extract_vat_candidates(&reversed_xml).contains(&expected_be),
        "scanner must catch reversed XML sibling order and XML-encoded digits"
    );
}

fn extract_json_vat_pairs(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (cc_key, num_key) in [
                ("country", "number"),
                ("countryCode", "vatNumber"),
                ("seen_country", "seen_number"),
            ] {
                if let (Some(Value::String(cc)), Some(Value::String(num))) =
                    (map.get(cc_key), map.get(num_key))
                {
                    let combined = format!("{}{}", cc.to_ascii_uppercase(), num.to_ascii_uppercase());
                    if validate_vat_number_format(&combined) {
                        out.push(combined);
                    }
                }
            }
            for child in map.values() {
                extract_json_vat_pairs(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                extract_json_vat_pairs(item, out);
            }
        }
        _ => {}
    }
}

#[test]
fn repository_contains_only_provably_unassignable_vat_numbers() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_files(&root, &mut files);

    let mut violations = Vec::new();
    for path in files {
        if !is_text_file(&path) {
            continue;
        }
        let content = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read text file {}: {err}", path.display()));
        let mut found = extract_vat_candidates(&content);
        if path.extension().and_then(|e| e.to_str()) == Some("json")
            && let Ok(parsed) = serde_json::from_str::<Value>(&content)
        {
            extract_json_vat_pairs(&parsed, &mut found);
        }

        for candidate in found {
            if !ALLOWED_SYNTHETIC_VATS.contains(&candidate.as_str()) {
                let rel = path.strip_prefix(&root).unwrap_or(&path);
                violations.push(format!("{}: {candidate}", rel.display()));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "found non-allowlisted valid-format VAT numbers:\n{}",
        violations.join("\n")
    );
}
