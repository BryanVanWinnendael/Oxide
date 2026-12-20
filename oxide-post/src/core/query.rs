//! The URL bar and the Params tab are two views of one thing. Editing either
//! side rewrites the other, so the URL always shows the enabled rows and the
//! rows always show the URL's query.

use super::model::*;

/// Splits a URL into base, query (without `?`) and fragment (with `#`). The
/// fragment goes first: a `#` ends the query even when it contains a `?`.
pub fn split_url_query(raw: &str) -> (&str, &str, &str) {
    let (base, fragment) = match raw.find('#') {
        Some(i) => (&raw[..i], &raw[i..]),
        None => (raw, ""),
    };
    match base.find('?') {
        Some(i) => (&base[..i], &base[i + 1..], fragment),
        None => (base, "", fragment),
    }
}

/// Reads a query string into enabled rows with decoded keys and values.
pub fn query_params(query: &str) -> Vec<KV> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|part| {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            KV { id: new_id("q"), key: unescape_query(k), value: unescape_query(v), enabled: true, secret: false }
        })
        .collect()
}

/// Go's `url.QueryEscape`: unreserved bytes stay, space becomes `+`.
pub fn query_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Go's `url.QueryUnescape`: `+` is a space; a bad escape is an error.
pub fn query_unescape(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (b.get(i + 1).and_then(|c| hex(*c)), b.get(i + 2).and_then(|c| hex(*c))) {
                    (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
                    _ => {
                        let end = (i + 3).min(b.len());
                        return Err(format!("invalid URL escape {:?}", String::from_utf8_lossy(&b[i..end])));
                    }
                }
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Escapes for the URL bar but keeps `{{variables}}` readable.
pub fn escape_query(s: &str) -> String {
    query_escape(s).replace("%7B", "{").replace("%7D", "}")
}

pub fn unescape_query(s: &str) -> String {
    query_unescape(s).unwrap_or_else(|_| s.to_string())
}

/// The enabled rows as a query string.
pub fn query_string(rows: &[KV]) -> String {
    rows.iter()
        .filter(|r| r.enabled && !r.key.trim().is_empty())
        .map(|r| format!("{}={}", escape_query(&r.key), escape_query(&r.value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Writes the rows into the URL. Disabled rows stay in the tab but leave the
/// URL, which is what gets sent.
pub fn sync_url_query(r: &mut Request) {
    let (base, query, fragment) = split_url_query(&r.url);
    let next = query_string(&r.query);
    if next == query {
        return;
    }
    let mut url = base.to_string();
    if !next.is_empty() {
        url.push('?');
        url.push_str(&next);
    }
    url.push_str(fragment);
    r.url = url;
}

/// Replaces the enabled rows with the URL's query. Disabled rows keep their
/// place, so switching a row off does not make it jump.
pub fn sync_query_from_url(r: &mut Request) {
    let parsed = query_params(split_url_query(&r.url).1);
    let mut out = Vec::with_capacity(r.query.len() + parsed.len());
    let mut p = 0;
    for row in &r.query {
        if !row.enabled {
            out.push(row.clone());
            continue;
        }
        if let Some(src) = parsed.get(p) {
            out.push(KV { key: src.key.clone(), value: src.value.clone(), ..row.clone() });
            p += 1;
        }
    }
    out.extend(parsed.into_iter().skip(p));
    if same_rows(&out, &r.query) {
        return;
    }
    r.query = out;
}

fn same_rows(a: &[KV], b: &[KV]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.key == y.key && x.value == y.value && x.enabled == y.enabled)
}

/// Turns a URL's query into rows for data saved before the Params tab
/// existed. Only runs when no rows are stored.
pub fn absorb_inline_query(r: &mut Request) {
    if !r.query.is_empty() {
        return;
    }
    let query = split_url_query(&r.url).1;
    if !query.is_empty() {
        r.query = query_params(query);
    }
}

/// The URL actually sent: the URL's own query is replaced by the enabled rows
/// (interpolated, sorted by key and encoded like Go's `url.Values.Encode`).
/// With no enabled rows the URL is used exactly as written.
pub fn apply_query_params(raw_url: &str, rows: &[KV], vars: &Vars) -> String {
    let mut values: Vec<(String, Vec<String>)> = vec![];
    for p in rows.iter().filter(|p| p.enabled && !p.key.trim().is_empty()) {
        let (k, v) = (interpolate(&p.key, vars), interpolate(&p.value, vars));
        match values.iter_mut().find(|(key, _)| *key == k) {
            Some((_, vs)) => vs.push(v),
            None => values.push((k, vec![v])),
        }
    }
    if values.is_empty() {
        return raw_url.to_string();
    }
    values.sort_by(|a, b| a.0.cmp(&b.0));
    let encoded: Vec<String> = values
        .iter()
        .flat_map(|(k, vs)| vs.iter().map(move |v| format!("{}={}", query_escape(k), query_escape(v))))
        .collect();
    let (base, _, fragment) = split_url_query(raw_url);
    format!("{base}?{}{fragment}", encoded.join("&"))
}

/// Go's `url.ParseQuery`: pairs in order, or an error on a bad escape or `;`.
pub fn parse_query(query: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = vec![];
    let mut err = None;
    for part in query.split('&').filter(|p| !p.is_empty()) {
        if part.contains(';') {
            err.get_or_insert_with(|| "invalid semicolon separator in query".to_string());
            continue;
        }
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        match (query_unescape(k), query_unescape(v)) {
            (Ok(k), Ok(v)) => out.push((k, v)),
            (Err(e), _) | (_, Err(e)) => {
                err.get_or_insert(e);
            }
        }
    }
    match err {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rq(url: &str) -> Request {
        Request { url: url.into(), ..Default::default() }
    }

    #[test]
    fn url_and_params_stay_in_sync() {
        let mut r = rq("https://api.test/search?q=a%20b&page=2#top");
        sync_query_from_url(&mut r);
        assert_eq!(r.query.len(), 2);
        assert_eq!((r.query[0].value.as_str(), r.query[1].key.as_str()), ("a b", "page"));

        r.query[1].value = "3".into();
        sync_url_query(&mut r);
        assert_eq!(r.url, "https://api.test/search?q=a+b&page=3#top");

        r.query[0].enabled = false;
        sync_url_query(&mut r);
        assert_eq!(r.url, "https://api.test/search?page=3#top");
        assert_eq!(r.query.len(), 2);
        assert!(!r.query[0].enabled);

        // Editing the URL keeps disabled rows where they are.
        r.url = "https://api.test/search?page=9".into();
        sync_query_from_url(&mut r);
        assert_eq!(r.query.len(), 2);
        assert!(!r.query[0].enabled);
        assert_eq!(r.query[1].value, "9");

        r.query.remove(0);
        sync_url_query(&mut r);
        assert_eq!(r.url, "https://api.test/search?page=9");

        // A URL with no query clears the enabled rows.
        r.url = "https://api.test/search".into();
        sync_query_from_url(&mut r);
        assert!(r.query.is_empty());
    }

    #[test]
    fn sync_keeps_variables_readable() {
        let mut r = rq("https://api.test/items");
        r.query = vec![KV { id: "q1".into(), key: "q".into(), value: "{{term}}".into(), enabled: true, secret: false }];
        sync_url_query(&mut r);
        assert_eq!(r.url, "https://api.test/items?q={{term}}");
    }

    #[test]
    fn load_absorbs_inline_query_once() {
        let mut r = rq("https://api.test/search?q=hello&off=x");
        absorb_inline_query(&mut r);
        assert_eq!(r.url, "https://api.test/search?q=hello&off=x");
        assert_eq!(r.query.len(), 2);
        assert_eq!(r.query[0].value, "hello");
        sync_query_from_url(&mut r);
        assert_eq!(r.query.len(), 2);
    }

    #[test]
    fn apply_query_params_replaces_the_inline_query() {
        let vars: Vars = [("term".to_string(), "a b&c".to_string())].into();
        let rows = vec![
            KV { key: "q".into(), value: "{{term}}".into(), enabled: true, ..Default::default() },
            KV { key: "limit".into(), value: "10".into(), enabled: true, ..Default::default() },
            KV { key: "off".into(), value: "x".into(), enabled: false, ..Default::default() },
            KV { key: "".into(), value: "ignored".into(), enabled: true, ..Default::default() },
        ];
        assert_eq!(apply_query_params("https://x.test/s?q=old#f", &rows, &vars), "https://x.test/s?limit=10&q=a+b%26c#f");
        assert_eq!(apply_query_params("https://x.test/s?q=old", &[], &vars), "https://x.test/s?q=old");
    }

    #[test]
    fn escaping_matches_go() {
        assert_eq!(query_escape("a b/é~"), "a+b%2F%C3%A9~");
        assert_eq!(query_unescape("a+b%2F%C3%A9").unwrap(), "a b/é");
        assert!(query_unescape("100%").is_err());
        assert_eq!(unescape_query("100%"), "100%");
        assert!(parse_query("a=1;b=2").is_err());
        assert_eq!(parse_query("b=2&a=1&&a").unwrap(), [("b".into(), "2".into()), ("a".into(), "1".into()), ("a".into(), String::new())]);
    }
}
