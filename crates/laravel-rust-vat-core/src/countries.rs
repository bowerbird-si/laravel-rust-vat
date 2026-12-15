//! ISO-3166-1-alpha2 country codes and EU VAT membership helpers.
//!
//! PHP equivalent: `Ibericode\Vat\Countries`.
//!
//! Provenance: `ibericode/vat` 2.2.2 (`src/Countries.php`, MIT), embedding English region
//! names from `symfony/intl` 6.3 (`Resources/data/regions/en.php`, MIT), generated from
//! ICU 74.1 / Unicode CLDR (`Unicode-3.0`), plus `XI` (Northern Ireland).

use crate::VatError;

/// All 250 ISO-3166-1-alpha2 country entries (including `XI` for Northern Ireland) in PHP order.
const COUNTRIES: &[(&str, &str)] = &[
    ("AD", "Andorra"),
    ("AE", "United Arab Emirates"),
    ("AF", "Afghanistan"),
    ("AG", "Antigua & Barbuda"),
    ("AI", "Anguilla"),
    ("AL", "Albania"),
    ("AM", "Armenia"),
    ("AO", "Angola"),
    ("AQ", "Antarctica"),
    ("AR", "Argentina"),
    ("AS", "American Samoa"),
    ("AT", "Austria"),
    ("AU", "Australia"),
    ("AW", "Aruba"),
    ("AX", "Åland Islands"),
    ("AZ", "Azerbaijan"),
    ("BA", "Bosnia & Herzegovina"),
    ("BB", "Barbados"),
    ("BD", "Bangladesh"),
    ("BE", "Belgium"),
    ("BF", "Burkina Faso"),
    ("BG", "Bulgaria"),
    ("BH", "Bahrain"),
    ("BI", "Burundi"),
    ("BJ", "Benin"),
    ("BL", "St. Barthélemy"),
    ("BM", "Bermuda"),
    ("BN", "Brunei"),
    ("BO", "Bolivia"),
    ("BQ", "Caribbean Netherlands"),
    ("BR", "Brazil"),
    ("BS", "Bahamas"),
    ("BT", "Bhutan"),
    ("BV", "Bouvet Island"),
    ("BW", "Botswana"),
    ("BY", "Belarus"),
    ("BZ", "Belize"),
    ("CA", "Canada"),
    ("CC", "Cocos (Keeling) Islands"),
    ("CD", "Congo - Kinshasa"),
    ("CF", "Central African Republic"),
    ("CG", "Congo - Brazzaville"),
    ("CH", "Switzerland"),
    ("CI", "Côte d’Ivoire"),
    ("CK", "Cook Islands"),
    ("CL", "Chile"),
    ("CM", "Cameroon"),
    ("CN", "China"),
    ("CO", "Colombia"),
    ("CR", "Costa Rica"),
    ("CU", "Cuba"),
    ("CV", "Cape Verde"),
    ("CW", "Curaçao"),
    ("CX", "Christmas Island"),
    ("CY", "Cyprus"),
    ("CZ", "Czechia"),
    ("DE", "Germany"),
    ("DJ", "Djibouti"),
    ("DK", "Denmark"),
    ("DM", "Dominica"),
    ("DO", "Dominican Republic"),
    ("DZ", "Algeria"),
    ("EC", "Ecuador"),
    ("EE", "Estonia"),
    ("EG", "Egypt"),
    ("EH", "Western Sahara"),
    ("ER", "Eritrea"),
    ("ES", "Spain"),
    ("ET", "Ethiopia"),
    ("FI", "Finland"),
    ("FJ", "Fiji"),
    ("FK", "Falkland Islands"),
    ("FM", "Micronesia"),
    ("FO", "Faroe Islands"),
    ("FR", "France"),
    ("GA", "Gabon"),
    ("GB", "United Kingdom"),
    ("GD", "Grenada"),
    ("GE", "Georgia"),
    ("GF", "French Guiana"),
    ("GG", "Guernsey"),
    ("GH", "Ghana"),
    ("GI", "Gibraltar"),
    ("GL", "Greenland"),
    ("GM", "Gambia"),
    ("GN", "Guinea"),
    ("GP", "Guadeloupe"),
    ("GQ", "Equatorial Guinea"),
    ("GR", "Greece"),
    ("GS", "South Georgia & South Sandwich Islands"),
    ("GT", "Guatemala"),
    ("GU", "Guam"),
    ("GW", "Guinea-Bissau"),
    ("GY", "Guyana"),
    ("HK", "Hong Kong SAR China"),
    ("HM", "Heard & McDonald Islands"),
    ("HN", "Honduras"),
    ("HR", "Croatia"),
    ("HT", "Haiti"),
    ("HU", "Hungary"),
    ("ID", "Indonesia"),
    ("IE", "Ireland"),
    ("IL", "Israel"),
    ("IM", "Isle of Man"),
    ("IN", "India"),
    ("IO", "British Indian Ocean Territory"),
    ("IQ", "Iraq"),
    ("IR", "Iran"),
    ("IS", "Iceland"),
    ("IT", "Italy"),
    ("JE", "Jersey"),
    ("JM", "Jamaica"),
    ("JO", "Jordan"),
    ("JP", "Japan"),
    ("KE", "Kenya"),
    ("KG", "Kyrgyzstan"),
    ("KH", "Cambodia"),
    ("KI", "Kiribati"),
    ("KM", "Comoros"),
    ("KN", "St. Kitts & Nevis"),
    ("KP", "North Korea"),
    ("KR", "South Korea"),
    ("KW", "Kuwait"),
    ("KY", "Cayman Islands"),
    ("KZ", "Kazakhstan"),
    ("LA", "Laos"),
    ("LB", "Lebanon"),
    ("LC", "St. Lucia"),
    ("LI", "Liechtenstein"),
    ("LK", "Sri Lanka"),
    ("LR", "Liberia"),
    ("LS", "Lesotho"),
    ("LT", "Lithuania"),
    ("LU", "Luxembourg"),
    ("LV", "Latvia"),
    ("LY", "Libya"),
    ("MA", "Morocco"),
    ("MC", "Monaco"),
    ("MD", "Moldova"),
    ("ME", "Montenegro"),
    ("MF", "St. Martin"),
    ("MG", "Madagascar"),
    ("MH", "Marshall Islands"),
    ("MK", "North Macedonia"),
    ("ML", "Mali"),
    ("MM", "Myanmar (Burma)"),
    ("MN", "Mongolia"),
    ("MO", "Macao SAR China"),
    ("MP", "Northern Mariana Islands"),
    ("MQ", "Martinique"),
    ("MR", "Mauritania"),
    ("MS", "Montserrat"),
    ("MT", "Malta"),
    ("MU", "Mauritius"),
    ("MV", "Maldives"),
    ("MW", "Malawi"),
    ("MX", "Mexico"),
    ("MY", "Malaysia"),
    ("MZ", "Mozambique"),
    ("NA", "Namibia"),
    ("NC", "New Caledonia"),
    ("NE", "Niger"),
    ("NF", "Norfolk Island"),
    ("NG", "Nigeria"),
    ("NI", "Nicaragua"),
    ("NL", "Netherlands"),
    ("NO", "Norway"),
    ("NP", "Nepal"),
    ("NR", "Nauru"),
    ("NU", "Niue"),
    ("NZ", "New Zealand"),
    ("OM", "Oman"),
    ("PA", "Panama"),
    ("PE", "Peru"),
    ("PF", "French Polynesia"),
    ("PG", "Papua New Guinea"),
    ("PH", "Philippines"),
    ("PK", "Pakistan"),
    ("PL", "Poland"),
    ("PM", "St. Pierre & Miquelon"),
    ("PN", "Pitcairn Islands"),
    ("PR", "Puerto Rico"),
    ("PS", "Palestinian Territories"),
    ("PT", "Portugal"),
    ("PW", "Palau"),
    ("PY", "Paraguay"),
    ("QA", "Qatar"),
    ("RE", "Réunion"),
    ("RO", "Romania"),
    ("RS", "Serbia"),
    ("RU", "Russia"),
    ("RW", "Rwanda"),
    ("SA", "Saudi Arabia"),
    ("SB", "Solomon Islands"),
    ("SC", "Seychelles"),
    ("SD", "Sudan"),
    ("SE", "Sweden"),
    ("SG", "Singapore"),
    ("SH", "St. Helena"),
    ("SI", "Slovenia"),
    ("SJ", "Svalbard & Jan Mayen"),
    ("SK", "Slovakia"),
    ("SL", "Sierra Leone"),
    ("SM", "San Marino"),
    ("SN", "Senegal"),
    ("SO", "Somalia"),
    ("SR", "Suriname"),
    ("SS", "South Sudan"),
    ("ST", "São Tomé & Príncipe"),
    ("SV", "El Salvador"),
    ("SX", "Sint Maarten"),
    ("SY", "Syria"),
    ("SZ", "Eswatini"),
    ("TC", "Turks & Caicos Islands"),
    ("TD", "Chad"),
    ("TF", "French Southern Territories"),
    ("TG", "Togo"),
    ("TH", "Thailand"),
    ("TJ", "Tajikistan"),
    ("TK", "Tokelau"),
    ("TL", "Timor-Leste"),
    ("TM", "Turkmenistan"),
    ("TN", "Tunisia"),
    ("TO", "Tonga"),
    ("TR", "Türkiye"),
    ("TT", "Trinidad & Tobago"),
    ("TV", "Tuvalu"),
    ("TW", "Taiwan"),
    ("TZ", "Tanzania"),
    ("UA", "Ukraine"),
    ("UG", "Uganda"),
    ("UM", "U.S. Outlying Islands"),
    ("US", "United States"),
    ("UY", "Uruguay"),
    ("UZ", "Uzbekistan"),
    ("VA", "Vatican City"),
    ("VC", "St. Vincent & Grenadines"),
    ("VE", "Venezuela"),
    ("VG", "British Virgin Islands"),
    ("VI", "U.S. Virgin Islands"),
    ("VN", "Vietnam"),
    ("VU", "Vanuatu"),
    ("WF", "Wallis & Futuna"),
    ("WS", "Samoa"),
    ("XI", "Northern Ireland"),
    ("YE", "Yemen"),
    ("YT", "Mayotte"),
    ("ZA", "South Africa"),
    ("ZM", "Zambia"),
    ("ZW", "Zimbabwe"),
];

/// EU VAT territory codes in the exact order returned by PHP `Countries::getCountryCodesInEU()`.
const EU_COUNTRY_CODES: &[&str] = &[
    "AT", "AX", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "GF", "GP", "GR", "HU", "HR",
    "IE", "IT", "LT", "LU", "LV", "MT", "MQ", "NL", "PL", "PT", "RE", "RO", "SE", "SI", "SK", "XI", "YT",
];

/// ISO-3166-1-alpha2 country lookup and EU VAT membership table.
///
/// PHP equivalent: `Ibericode\Vat\Countries`.
///
/// Unlike PHP's `ArrayAccess` implementation, this table is read-only by type so mutation
/// errors are prevented at compile time.
///
/// ```
/// use laravel_rust_vat_core::Countries;
///
/// let countries = Countries::new();
/// assert_eq!(countries.get("NL").ok(), Some("Netherlands"));
/// assert!(countries.is_country_code_in_eu("NL"));
/// assert!(countries.is_country_code_in_eu("XI"));
/// assert!(!countries.is_country_code_in_eu("GB"));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Countries;

impl Countries {
    /// Creates a new `Countries` lookup handle.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Returns all 250 `(code, name)` entries in PHP iteration order.
    #[must_use]
    pub const fn all(&self) -> &'static [(&'static str, &'static str)] {
        COUNTRIES
    }

    /// Returns the number of country entries (250).
    #[must_use]
    pub const fn len(&self) -> usize {
        COUNTRIES.len()
    }

    /// Returns `false`; the built-in country table is never empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        COUNTRIES.is_empty()
    }

    /// Returns `true` if `code` is a known uppercase ISO-3166-1-alpha2 code (or `XI`).
    ///
    /// Case-sensitive, matching PHP `Countries::hasCountryCode()`.
    #[must_use]
    pub fn has_country_code(&self, code: &str) -> bool {
        COUNTRIES.binary_search_by_key(&code, |(k, _)| *k).is_ok()
    }

    /// Returns the English country name for `code`.
    ///
    /// Case-sensitive, matching PHP `Countries::offsetGet()`.
    ///
    /// # Errors
    ///
    /// Returns [`VatError::InvalidCountryCode`] when `code` is not in the table.
    pub fn get(&self, code: &str) -> Result<&'static str, VatError> {
        COUNTRIES
            .binary_search_by_key(&code, |(k, _)| *k)
            .map(|idx| COUNTRIES[idx].1)
            .map_err(|_| VatError::InvalidCountryCode(code.to_owned()))
    }

    /// Returns the 34 EU VAT territory codes in PHP order.
    ///
    /// Includes the 27 EU member states plus `AX`, `GF`, `GP`, `MQ`, `RE`, `XI`, and `YT`.
    /// Excludes `GB` (post-Brexit). PHP equivalent: `Countries::getCountryCodesInEU()`.
    #[must_use]
    pub const fn eu_country_codes(&self) -> &'static [&'static str] {
        EU_COUNTRY_CODES
    }

    /// Returns `true` if `code` is treated as part of the EU for VAT purposes.
    ///
    /// Case-sensitive, matching PHP `Countries::isCountryCodeInEU()`.
    #[must_use]
    pub fn is_country_code_in_eu(&self, code: &str) -> bool {
        EU_COUNTRY_CODES.contains(&code)
    }

    /// Returns an iterator over all `(code, name)` pairs in PHP order.
    pub fn iter(&self) -> std::iter::Copied<std::slice::Iter<'static, (&'static str, &'static str)>> {
        COUNTRIES.iter().copied()
    }
}

impl IntoIterator for Countries {
    type Item = (&'static str, &'static str);
    type IntoIter = std::iter::Copied<std::slice::Iter<'static, (&'static str, &'static str)>>;

    fn into_iter(self) -> Self::IntoIter {
        COUNTRIES.iter().copied()
    }
}

impl IntoIterator for &Countries {
    type Item = (&'static str, &'static str);
    type IntoIter = std::iter::Copied<std::slice::Iter<'static, (&'static str, &'static str)>>;

    fn into_iter(self) -> Self::IntoIter {
        COUNTRIES.iter().copied()
    }
}

/// The 27 EU member states within the EU VAT Directive 2006/112/EC general territorial scope.
///
/// Excludes territories excluded from the EU VAT area (`AX`, `GF`, `GP`, `MQ`, `RE`, `YT`)
/// and Northern Ireland (`XI`, which applies to goods only under the Windsor Framework).
const EU_VAT_DIRECTIVE_MEMBER_STATES: &[&str] = &[
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "GR", "HR", "HU", "IE", "IT", "LT",
    "LU", "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI", "SK",
];

/// Maps a 2-letter VIES VAT prefix (`EL` for Greece, or standard ISO code) to its ISO-3166-1-alpha2
/// country code (`GR` for Greece).
///
/// ```
/// use laravel_rust_vat_core::vat_prefix_to_country_code;
///
/// assert_eq!(vat_prefix_to_country_code("EL"), "GR");
/// assert_eq!(vat_prefix_to_country_code("NL"), "NL");
/// ```
#[must_use]
pub fn vat_prefix_to_country_code(prefix: &str) -> &str {
    match prefix {
        "EL" => "GR",
        other => other,
    }
}

/// Preliminary check for whether a cross-border B2B supply between two EU member states may
/// qualify for intra-community VAT reverse charge.
///
/// Checks that:
/// - both `seller_country` and `buyer_country` are among the 27 EU member states inside the
///   EU VAT Directive 2006/112/EC general territorial scope (excluding `AX`, `GF`, `GP`, `MQ`,
///   `RE`, `YT`, and `XI` which applies to intra-EU goods trade only under the Windsor Framework),
/// - `seller_country` and `buyer_country` differ, and
/// - `has_valid_buyer_vat` is `true` (the caller must verify that the VAT number is valid and
///   belongs to `buyer_country`, using [`vat_prefix_to_country_code`]).
///
/// This is a preliminary country-and-flag check only; applications must still verify supply type,
/// place-of-supply rules, and buyer establishment. Note that [`Countries::is_country_code_in_eu`]
/// matches upstream PHP `ibericode/vat`'s broader 34-code list.
///
/// ```
/// use laravel_rust_vat_core::is_eu_reverse_charge;
///
/// assert!(is_eu_reverse_charge("NL", "DE", true));
/// assert!(!is_eu_reverse_charge("NL", "DE", false));
/// assert!(!is_eu_reverse_charge("NL", "NL", true));
/// assert!(!is_eu_reverse_charge("NL", "US", true));
/// assert!(!is_eu_reverse_charge("NL", "AX", true));
/// ```
#[must_use]
pub fn is_eu_reverse_charge(seller_country: &str, buyer_country: &str, has_valid_buyer_vat: bool) -> bool {
    if !has_valid_buyer_vat || seller_country == buyer_country {
        return false;
    }
    EU_VAT_DIRECTIVE_MEMBER_STATES.contains(&seller_country)
        && EU_VAT_DIRECTIVE_MEMBER_STATES.contains(&buyer_country)
}
