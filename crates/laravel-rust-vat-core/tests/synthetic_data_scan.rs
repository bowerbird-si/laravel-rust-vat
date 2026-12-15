//! Synthetic test data invariant scan.
//!
//! Ensures every valid-format VAT number anywhere in the repository (conformance cases/fixtures,
//! Rust source, tests, docs, README, and fuzz corpora) is provably unassignable to a real company.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use laravel_rust_vat_core::validate_vat_number_format;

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
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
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

fn extract_vat_candidates(text: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric())) {
        if (4..=16).contains(&token.len()) && token.as_bytes()[..2].iter().all(u8::is_ascii_alphabetic) {
            let upper = token.to_ascii_uppercase();
            if validate_vat_number_format(&upper) {
                candidates.push(upper);
            }
        }
    }
    candidates
}

#[test]
fn repository_contains_only_provably_unassignable_vat_numbers() {
    let root = repo_root();
    let mut files = Vec::new();
    collect_files(&root, &mut files);

    let mut violations = Vec::new();
    for path in files {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for candidate in extract_vat_candidates(&content) {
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
