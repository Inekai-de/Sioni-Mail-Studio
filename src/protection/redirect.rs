//! Local extraction for link inspection. No request is made and no URL is opened.
//! The returned URLs are embedded hints, not confirmed network destinations.
use percent_encoding::percent_decode_str;
use url::{Position, Url};

const MAX_BYTES: usize = 8192;
const MAX_HOPS: usize = 4;

pub(super) fn destinations(url: &Url) -> Vec<Url> {
    let mut chain = Vec::new();
    for _ in 0..MAX_HOPS {
        let wrapper = chain.last().unwrap_or(url);
        let Some(next) = target(wrapper) else { break };
        if &next == url || chain.contains(&next) {
            break;
        }
        chain.push(next);
    }
    chain
}

fn target(wrapper: &Url) -> Option<Url> {
    if wrapper.as_str().len() > MAX_BYTES
        || !matches!(wrapper.scheme(), "http" | "https")
        || wrapper.port().is_some()
        || !wrapper.username().is_empty()
        || wrapper.password().is_some()
    {
        return None;
    }
    let domain = wrapper.domain()?;
    let host = domain.strip_suffix('.').unwrap_or(domain);
    let bare = host.strip_prefix("www.").unwrap_or(host);
    let safelink = host == "safelinks.protection.outlook.com"
        || host
            .strip_suffix(".safelinks.protection.outlook.com")
            .is_some_and(|region| {
                !region.is_empty()
                    && region
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
    let google = matches!(
        bare,
        "google.com"
            | "google.de"
            | "google.at"
            | "google.ch"
            | "google.co.uk"
            | "google.fr"
            | "google.it"
            | "google.pt"
            | "google.es"
            | "google.nl"
    );
    let proofpoint = matches!(host, "urldefense.proofpoint.com" | "urldefense.com");
    let raw = match wrapper.path() {
        "/url" if google => parameter(wrapper, &["q", "url"])?,
        "/" if safelink => parameter(wrapper, &["url"])?,
        "/l.php"
            if matches!(
                host,
                "facebook.com"
                    | "www.facebook.com"
                    | "m.facebook.com"
                    | "l.facebook.com"
                    | "lm.facebook.com"
            ) =>
        {
            parameter(wrapper, &["u"])?
        }
        "/redirect" if matches!(host, "youtube.com" | "www.youtube.com" | "m.youtube.com") => {
            parameter(wrapper, &["q"])?
        }
        "/v1/url" if proofpoint => parameter(wrapper, &["u"])?,
        "/v2/url" if proofpoint => {
            // URL Defense v2 uses '_' for '/' and '-HH' for escaped bytes.
            let escaped = parameter(wrapper, &["u"])?
                .replace('_', "/")
                .replace('-', "%");
            percent_decode_str(&escaped)
                .decode_utf8()
                .ok()?
                .into_owned()
        }
        path if proofpoint && path.starts_with("/v3/__") => {
            // Only literal v3 destinations. Encoded '*' runs require a replacement token.
            // The original query may be in the wrapper's query, outside path().
            let (literal, suffix) = wrapper[Position::BeforePath..]
                .strip_prefix("/v3/__")?
                .split_once("__;!!")?;
            if literal.contains('*') || literal.contains("__;") || suffix.is_empty() {
                return None;
            }
            literal.to_owned()
        }
        _ => return None,
    };
    parse_target(&raw)
}

// Duplicate destination parameters have ambiguous first/last-value semantics.
fn parameter(url: &Url, names: &[&str]) -> Option<String> {
    let mut values = url.query_pairs().filter_map(|(key, value)| {
        (names.contains(&key.as_ref()) && !value.is_empty()).then_some(value)
    });
    let first = values.next()?;
    values.next().is_none().then(|| first.into_owned())
}

fn parse_target(value: &str) -> Option<Url> {
    // One further encoding layer is common inside a query parameter. Stop as soon
    // as an absolute URL exists so that %2F, %26, etc. in its own path/query survive.
    let decoded;
    let text = if value.contains("://") {
        value
    } else {
        decoded = percent_decode_str(value).decode_utf8().ok()?;
        &decoded
    };
    let (scheme, address) = text.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || address.is_empty()
        || address.starts_with('/')
        || text.contains(['\\', '\u{fffd}'])
        || text
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || super::bidi(c))
        || percent_decode_str(text)
            .decode_utf8_lossy()
            .chars()
            .any(|c| c.is_control() || super::bidi(c))
    {
        return None;
    }
    let parsed = Url::parse(text).ok()?;
    (parsed.has_host() && parsed.as_str().len() <= MAX_BYTES).then_some(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(input: &str) -> Vec<Url> {
        destinations(&Url::parse(input).unwrap())
    }

    #[test]
    fn known_links_reveal_only_embedded_web_addresses() {
        for wrapper in [
            "https://www.google.de/url?q=&url=https%3A%2F%2Fexample.test%2Fa",
            "https://google.com/url?q=https%253A%252F%252Fexample.test%252Fa",
            "https://EUR04.safelinks.protection.outlook.com/?url=https%3A%2F%2Fexample.test%2Fa&data=test",
            "https://l.facebook.com/l.php?u=https%3A%2F%2Fexample.test%2Fa&h=local",
            "https://www.youtube.com/redirect?event=description&q=https://example.test/a",
            "https://urldefense.proofpoint.com/v1/url?u=https%3A%2F%2Fexample.test%2Fa&k=test",
            "https://urldefense.proofpoint.com/v2/url?u=https-3A__example.test_a&d=test",
            "https://urldefense.com/v3/__https://example.test/a__;!!test!sample$",
        ] {
            assert_eq!(targets(wrapper), [Url::parse("https://example.test/a").unwrap()], "{wrapper}");
        }
    }

    #[test]
    fn nested_links_keep_escapes_and_stop_after_four_hops() {
        let end = Url::parse("https://example.test/a%2Fb?name=x%26y&more=1").unwrap();
        let mut current = end.clone();
        let mut expected = Vec::new();
        for _ in 0..5 {
            expected.insert(0, current.clone());
            let mut wrapper = Url::parse("https://www.google.com/url").unwrap();
            wrapper.query_pairs_mut().append_pair("q", current.as_str());
            current = wrapper;
            assert_eq!(
                destinations(&current),
                expected[..expected.len().min(MAX_HOPS)]
            );
        }
        assert_eq!(targets("https://urldefense.com/v3/__https://example.test/a%2Fb?name=x%26y&more=1__;!!test!sample$"), [end]);
        assert_eq!(targets("https://urldefense.proofpoint.com/v2/url?u=https-3A__my-2Dsite.test_a-5Fb-3Fone-3D2-26two-3D3&d=t")[0].as_str(), "https://my-site.test/a_b?one=2&two=3");
    }

    #[test]
    fn ordinary_queries_impostors_ambiguous_values_and_unsafe_input_are_ignored() {
        for input in [
            "https://example.test/?url=https://other.test/",
            "https://google.com/search?q=https://example.test/",
            "https://google.com.evil.test/url?q=https://example.test/",
            "https://notgoogle.com/url?q=https://example.test/",
            "https://google.com@evil.test/url?q=https://example.test/",
            "https://evil-safelinks.protection.outlook.com/?url=https://example.test/",
            "https://eur.safelinks.protection.outlook.com.evil.test/?url=https://example.test/",
            "https://l.facebook.com/blog/l.php?u=https://example.test/",
            "https://www.youtube.com/watch?q=https://example.test/",
            "https://urldefense.com/v3/__https://example.test/*__;AA!!test!sample$",
            "https://www.google.com/url?q=https://example.test/&q=https://other.test/",
            "https://www.google.com/url?q=javascript%3Aalert%281%29",
            "https://www.google.com/url?q=file:///path",
            "https://www.google.com/url?q=//example.test/",
            "https://www.google.com/url?q=https%3A%2F%2Fexample.test%2F%0Aabc",
            "https://www.google.com/url?q=https%3A%2F%2Fexample.test%2F%250Dabc",
            "https://www.google.com/url?q=https://example.test/%E2%80%AEabc",
        ] {
            assert!(targets(input).is_empty(), "{input}");
        }
        assert!(targets(&format!(
            "https://google.com/url?q=https://example.test/{}",
            "a".repeat(MAX_BYTES)
        ))
        .is_empty());
    }
}
