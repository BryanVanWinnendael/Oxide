//! Completions for header keys and values as they are typed.

/// Header names, in the casing a field takes when one is accepted.
pub const HEADER_NAMES: &[&str] = &[
    "Accept",
    "Accept-Charset",
    "Accept-Encoding",
    "Accept-Language",
    "Authorization",
    "Cache-Control",
    "Connection",
    "Content-Disposition",
    "Content-Encoding",
    "Content-Language",
    "Content-Length",
    "Content-Type",
    "Cookie",
    "Date",
    "Expect",
    "Forwarded",
    "From",
    "Host",
    "If-Match",
    "If-Modified-Since",
    "If-None-Match",
    "If-Range",
    "If-Unmodified-Since",
    "Max-Forwards",
    "Origin",
    "Pragma",
    "Proxy-Authorization",
    "Range",
    "Referer",
    "Referrer-Policy",
    "TE",
    "Trailer",
    "Transfer-Encoding",
    "Upgrade",
    "User-Agent",
    "Vary",
    "Via",
    "Warning",
    "X-Api-Key",
    "X-Correlation-ID",
    "X-Forwarded-For",
    "X-Forwarded-Host",
    "X-Forwarded-Proto",
    "X-Real-IP",
    "X-Request-ID",
];

/// The values a known header usually takes, in order of preference. Keys are
/// lowercase.
pub fn header_values(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "accept" => &[
            "application/json",
            "text/plain",
            "text/html",
            "application/xml",
            "application/x-www-form-urlencoded",
            "multipart/form-data",
            "*/*",
        ],
        "accept-charset" => &["utf-8", "iso-8859-1", "*"],
        "accept-encoding" => &["gzip", "deflate", "br", "identity", "gzip, deflate, br"],
        "accept-language" => &["en-US", "en-GB", "en", "nl", "de", "fr", "es", "*"],
        "authorization" | "proxy-authorization" => &["Bearer {{token}}", "Basic {{credentials}}"],
        "cache-control" => &["no-cache", "no-store", "max-age=0", "must-revalidate", "public", "private"],
        "connection" => &["keep-alive", "close"],
        "content-encoding" => &["gzip", "deflate", "br", "identity"],
        "content-type" => &[
            "application/json",
            "application/x-www-form-urlencoded",
            "multipart/form-data",
            "text/plain",
            "text/html",
            "application/xml",
            "application/octet-stream",
        ],
        "expect" => &["100-continue"],
        "if-match" | "if-none-match" => &["*"],
        "origin" => &["*", "{{baseUrl}}"],
        "pragma" => &["no-cache"],
        "range" => &["bytes=0-1023", "bytes=0-"],
        "referer" => &["{{baseUrl}}"],
        "te" => &["trailers"],
        "transfer-encoding" => &["chunked"],
        "user-agent" => &["Oxide Post/1.0", "Mozilla/5.0", "curl/8.0"],
        "vary" => &["Accept", "Accept-Encoding", "Origin"],
        "x-api-key" => &["{{apiKey}}"],
        "x-correlation-id" | "x-request-id" => &["{{requestId}}"],
        _ => return None,
    })
}

/// Keeps the popover a glance, not a list to read.
pub const MAX_HEADER_SUGGESTIONS: usize = 6;

/// One completion and the part that matched the query, in chars.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub text: String,
    pub match_start: usize,
    pub match_end: usize,
}

/// What to offer for a header field: `field` is "key" or "value". Values are
/// only offered for a key the catalog knows.
pub fn header_suggestions(field: &str, key: &str, query: &str) -> Vec<Suggestion> {
    if field == "key" {
        return match_suggestions(HEADER_NAMES, query);
    }
    match header_values(&key.trim().to_lowercase()) {
        Some(values) => match_suggestions(values, query),
        None => vec![],
    }
}

/// Catalog entries the query starts, or that start a word within them ("acc"
/// finds Accept, "plain" finds text/plain). An exact match comes first, then
/// earlier matches, in catalog order.
pub fn match_suggestions(catalog: &[&str], query: &str) -> Vec<Suggestion> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return vec![];
    }
    let qlen = q.chars().count();
    let mut out: Vec<Suggestion> = catalog
        .iter()
        .filter_map(|item| {
            suggestion_match(item, &q).map(|start| Suggestion { text: item.to_string(), match_start: start, match_end: start + qlen })
        })
        .collect();
    out.sort_by_key(|s| (!s.text.eq_ignore_ascii_case(&q), s.match_start));
    out.truncate(MAX_HEADER_SUGGESTIONS);
    out
}

/// Where the query matches: at the start, or after `/`, `-`, `_` or a space.
fn suggestion_match(label: &str, query: &str) -> Option<usize> {
    let lower = label.to_lowercase();
    if lower.starts_with(query) {
        return Some(0);
    }
    lower
        .char_indices()
        .find(|(i, c)| matches!(c, '/' | '-' | '_' | ' ') && lower[i + 1..].starts_with(query))
        .map(|(i, _)| lower[..=i].chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(items: &[Suggestion]) -> Vec<&str> {
        items.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn key_suggestions_follow_typing() {
        assert_eq!(texts(&header_suggestions("key", "", "acc")), ["Accept", "Accept-Charset", "Accept-Encoding", "Accept-Language"]);
        assert_eq!(texts(&header_suggestions("key", "", "accept"))[0], "Accept");
        assert_eq!(texts(&header_suggestions("key", "", "encoding")), ["Accept-Encoding", "Content-Encoding", "Transfer-Encoding"]);
    }

    #[test]
    fn value_suggestions_follow_the_key() {
        let got = header_suggestions("value", "Accept", "t");
        assert_eq!(texts(&got)[..2], ["text/plain", "text/html"]);
        assert_eq!(texts(&header_suggestions("value", "content-type", "j"))[0], "application/json");
        assert!(header_suggestions("value", "X-Unknown", "t").is_empty());
        assert!(header_suggestions("key", "", "   ").is_empty());
    }

    #[test]
    fn match_points_at_what_was_typed() {
        let items = header_suggestions("value", "Content-Type", "json");
        let s = &items[0];
        assert_eq!(s.text, "application/json");
        let typed: String = s.text.chars().skip(s.match_start).take(s.match_end - s.match_start).collect();
        assert_eq!(typed, "json");
    }

    #[test]
    fn suggestions_are_capped() {
        let got = header_suggestions("key", "", "a");
        assert!(!got.is_empty() && got.len() <= MAX_HEADER_SUGGESTIONS);
    }
}
