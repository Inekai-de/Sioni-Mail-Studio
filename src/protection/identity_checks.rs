//! Conservative on-device signals. These never authenticate a sender or file a mail on their own.
use super::{bidi, BRAND_MISMATCH, INVISIBLE, MIXED};
use icu_properties::{
    props::{DefaultIgnorableCodePoint, Script},
    CodePointMapData, CodePointSetData,
};

fn hidden(c: char) -> bool {
    !c.is_ascii()
        && CodePointSetData::new::<DefaultIgnorableCodePoint>().contains(c)
        && !matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

pub(super) fn check(text: &str, address: bool) -> i64 {
    if text.is_ascii() {
        return 0;
    }
    let mut flags = 0;
    let mut word = 0u8;
    let mut gap = false;
    let scripts = CodePointMapData::<Script>::new();
    for c in text.chars() {
        if bidi(c) {
            flags |= INVISIBLE;
            continue;
        }
        if hidden(c) {
            // Skip emoji joiners and preheader padding. A break inside a token is suspicious.
            if address && !matches!(c, '\u{200c}' | '\u{200d}') {
                flags |= INVISIBLE;
            }
            gap |= word != 0;
            continue;
        }
        if c.is_alphanumeric() {
            if gap {
                flags |= INVISIBLE
            }
            gap = false;
            word |= match scripts.get(c) {
                Script::Latin => 1,
                Script::Greek => 2,
                Script::Cyrillic => 4,
                _ => 8,
            };
            if (word & 7).count_ones() > 1 {
                flags |= MIXED;
            }
        } else if !matches!(c, '\u{0300}'..='\u{036f}') {
            word = 0;
            gap = false;
        }
    }
    flags
}

// Common names and typical domains, not a whitelist. Third-party senders can be legitimate.
const BRANDS: &[(&str, &[&str])] = &[
    (
        "strato",
        &[
            "strato.de",
            "strato.com",
            "strato.eu",
            "strato.es",
            "strato.fr",
            "strato.nl",
            "strato.co.uk",
            "strato-hosting.co.uk",
        ],
    ),
    (
        "paypal",
        &[
            "paypal.com",
            "paypal.de",
            "paypal.co.uk",
            "paypal.fr",
            "paypal.it",
            "paypal.es",
            "paypal.com.br",
        ],
    ),
    (
        "microsoft",
        &[
            "microsoft.com",
            "microsoft.de",
            "microsoftonline.com",
            "accountprotection.microsoft.com",
            "microsoft365.com",
            "office.com",
            "microsoftsupport.com",
            "microsoftemail.com",
        ],
    ),
    (
        "amazon",
        &[
            "amazon.de",
            "amazon.com",
            "amazon.fr",
            "amazon.it",
            "amazon.es",
            "amazon.co.uk",
            "amazon.nl",
            "amazon.com.br",
            "amazon.at",
            "amazon.ca",
            "amazon.co.jp",
            "amazon.in",
            "amazon.com.au",
            "amazon.pl",
            "amazon.se",
            "amazonbusiness.com",
            "amazonpay.com",
        ],
    ),
    (
        "dhl",
        &[
            "dhl.com",
            "dhl.de",
            "deutschepost.de",
            "dhlparcel.de",
            "dhl.nl",
            "dhl.fr",
            "dhl.es",
            "dhl.it",
            "dhl.co.uk",
        ],
    ),
    ("apple", &["apple.com", "apple.de", "itunes.com"]),
    (
        "ionos",
        &[
            "ionos.de",
            "ionos.com",
            "ionos.fr",
            "ionos.es",
            "ionos.it",
            "ionos.co.uk",
            "ionos.at",
        ],
    ),
    ("netflix", &["netflix.com"]),
];

pub(super) fn brand(name: &str, sender: &str) -> i64 {
    let Some((_, domain)) = sender.rsplit_once('@') else {
        return 0;
    };
    if name.is_empty() || name.len() > 2048 || name.contains('@') {
        return 0;
    }
    let normalized = icu_normalizer::ComposingNormalizerBorrowed::new_nfkc().normalize(name);
    let cleaned: String = normalized
        .chars()
        .filter(|c| !hidden(*c))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let mut words = cleaned
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    let Some(mut word) = words.next() else {
        return 0;
    };
    if matches!(
        word,
        "service" | "support" | "info" | "team" | "kundenservice" | "kundendienst" | "sicherheit"
    ) {
        word = words.next().unwrap_or("");
    }
    let Some((_, domains)) = BRANDS.iter().find(|(brand, _)| word == *brand) else {
        return 0;
    };
    let domain = domain.trim_end_matches('.').to_ascii_lowercase();
    if domains
        .iter()
        .any(|d| domain == *d || domain.strip_suffix(d).is_some_and(|p| p.ends_with('.')))
    {
        0
    } else {
        BRAND_MISMATCH
    }
}
