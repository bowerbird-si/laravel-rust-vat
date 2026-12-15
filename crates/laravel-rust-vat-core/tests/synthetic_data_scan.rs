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

    // 3. Split XML tags `<...countryCode>CC</...><...vatNumber>NUM</...>`
    let lower = text.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(cc_pos) = lower[search_from..].find("countrycode>") {
        let cc_start = search_from + cc_pos + "countrycode>".len();
        if let Some(cc_end_rel) = text[cc_start..].find('<') {
            let cc = text[cc_start..cc_start + cc_end_rel].trim();
            let after_cc = cc_start + cc_end_rel;
            if let Some(num_pos) = lower[after_cc..].find("vatnumber>") {
                let num_start = after_cc + num_pos + "vatnumber>".len();
                if let Some(num_end_rel) = text[num_start..].find('<') {
                    let num = text[num_start..num_start + num_end_rel].trim();
                    let combined = format!("{}{}", cc.to_ascii_uppercase(), num.to_ascii_uppercase());
                    if validate_vat_number_format(&combined) {
                        candidates.push(combined);
                    }
                }
            }
            search_from = after_cc;
        } else {
            break;
        }
    }

    candidates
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
