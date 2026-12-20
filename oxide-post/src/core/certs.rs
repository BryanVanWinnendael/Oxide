//! Client certificates: PFX/P12 files with a password, copied into the
//! store's `certificates` folder and picked per request host.

use super::model::*;
use super::store::Store;
use anyhow::anyhow;
use sha2::{Digest, Sha256};
use std::path::Path;
use x509_parser::asn1_rs::ToDer;
use x509_parser::prelude::*;

/// A PFX opened with its password: the leaf certificate and the CA chain, DER.
pub struct ParsedPfx {
    pub leaf: Vec<u8>,
    pub chain: Vec<Vec<u8>>,
}

/// What the HTTP client needs to present a certificate.
pub struct ClientIdentity {
    pub identity: reqwest::Identity,
    /// CA certificates from the PFX, trusted next to the system roots.
    pub chain: Vec<reqwest::Certificate>,
}

/// Opens a PFX. Errors are the user-facing messages.
pub fn read_pfx(bytes: &[u8], password: &str) -> anyhow::Result<ParsedPfx> {
    use p12_keystore::{KeyStore, KeyStoreEntry, error::Error};
    let ks = KeyStore::from_pkcs12(bytes, password).map_err(|e| match e {
        Error::MacError(_) | Error::UnpadError | Error::InvalidLength | Error::Pkcs5Error(_) => {
            anyhow!("could not open the PFX. Check the password and try again")
        }
        Error::DerError(_) | Error::InvalidVersion | Error::UnsupportedContentType => {
            anyhow!("this file is not a valid PFX/P12 certificate")
        }
        e => anyhow!("{e}"),
    })?;
    let Some((_, key_chain)) = ks.private_key_chain() else {
        anyhow::bail!("this PFX has no private key and certificate");
    };
    let Some(leaf) = key_chain.chain().first() else {
        anyhow::bail!("this PFX has no private key and certificate");
    };
    let mut chain: Vec<Vec<u8>> = key_chain.chain()[1..].iter().map(|c| c.as_der().to_vec()).collect();
    for (_, entry) in ks.entries() {
        if let KeyStoreEntry::Certificate(c) = entry
            && c.as_der() != leaf.as_der() && !chain.iter().any(|d| d == c.as_der()) {
                chain.push(c.as_der().to_vec());
            }
    }
    Ok(ParsedPfx { leaf: leaf.as_der().to_vec(), chain })
}

/// The details shown for a certificate, like the Go build's certInfo.
pub fn cert_info(der: &[u8], host: &str) -> anyhow::Result<Certificate> {
    let (_, cert) = X509Certificate::from_der(der).map_err(|e| anyhow!("this certificate cannot be read: {e}"))?;
    let fingerprint: Vec<String> = Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect();
    let issuer_cn = common_name(cert.issuer());
    let serial_hex: String = cert.raw_serial().iter().map(|b| format!("{b:02x}")).collect();
    let serial = serial_hex.trim_start_matches('0');
    Ok(Certificate {
        name: common_name(cert.subject()),
        subject: go_name(cert.subject()),
        issuer: if issuer_cn.is_empty() { go_name(cert.issuer()) } else { issuer_cn },
        not_before: utc_rfc3339(cert.validity().not_before.timestamp()),
        not_after: utc_rfc3339(cert.validity().not_after.timestamp()),
        serial: if serial.is_empty() { "0".into() } else { serial.into() },
        fingerprint: fingerprint.join(":"),
        host: host.into(),
        created_at: now_rfc3339(),
        has_password: true,
        ..Default::default()
    })
}

fn utc_rfc3339(secs: i64) -> String {
    jiff::Timestamp::from_second(secs).map(|t| t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default()
}

fn attr_value(a: &AttributeTypeAndValue) -> String {
    a.as_str().map(str::to_string).unwrap_or_else(|_| String::from_utf8_lossy(a.attr_value().data).into_owned())
}

fn common_name(name: &X509Name) -> String {
    name.iter_common_name().next().map(attr_value).unwrap_or_default()
}

/// Go's `pkix.Name.String()`: known attributes in Go's order, reversed, each
/// type's values joined by `+`, RDNs joined by `,`.
fn go_name(name: &X509Name) -> String {
    use x509_parser::oid_registry::*;
    let known = [
        (OID_X509_COUNTRY_NAME, "C"),
        (OID_X509_STATE_OR_PROVINCE_NAME, "ST"),
        (OID_X509_LOCALITY_NAME, "L"),
        (OID_X509_STREET_ADDRESS, "STREET"),
        (OID_X509_POSTAL_CODE, "POSTALCODE"),
        (OID_X509_ORGANIZATION_NAME, "O"),
        (OID_X509_ORGANIZATIONAL_UNIT, "OU"),
        (OID_X509_COMMON_NAME, "CN"),
        (OID_X509_SERIALNUMBER, "SERIALNUMBER"),
    ];
    let attrs: Vec<&AttributeTypeAndValue> = name.iter_attributes().collect();
    let mut rdns: Vec<String> = vec![];
    for (oid, label) in &known {
        let values: Vec<String> =
            attrs.iter().filter(|a| a.attr_type() == oid).map(|a| format!("{label}={}", escape_dn(&attr_value(a)))).collect();
        if !values.is_empty() {
            rdns.push(values.join("+"));
        }
    }
    for a in attrs.iter().filter(|a| !known.iter().any(|(oid, _)| a.attr_type() == oid)) {
        let hex: String = a.attr_value().to_der_vec().unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect();
        rdns.push(format!("{}=#{hex}", a.attr_type().to_id_string()));
    }
    rdns.reverse();
    rdns.join(",")
}

fn escape_dn(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let edge = (i == 0 && (c == ' ' || c == '#')) || (i == chars.len() - 1 && c == ' ');
        if edge || matches!(c, ',' | '+' | '"' | '\\' | '<' | '>' | ';') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Store {
    /// Checks a PFX and its password without importing it.
    pub fn test_pfx(&self, path: &Path, password: &str) -> anyhow::Result<Certificate> {
        let pfx = read_pfx(&std::fs::read(path)?, password)?;
        let mut info = cert_info(&pfx.leaf, "")?;
        info.name = file_stem(path);
        Ok(info)
    }

    /// Copies a PFX into the store and keeps its password. The caller adds
    /// the returned certificate to `Data::certificates`.
    pub fn import_pfx(&self, path: &Path, password: &str, host: &str) -> anyhow::Result<Certificate> {
        let bytes = std::fs::read(path)?;
        let pfx = read_pfx(&bytes, password)?;
        let id = new_id("cert");
        let file_name = format!("{id}.pfx");
        std::fs::create_dir_all(self.cert_dir())?;
        std::fs::write(self.cert_dir().join(&file_name), &bytes)?;
        let mut info = cert_info(&pfx.leaf, host.trim())?;
        info.id = id.clone();
        info.file_name = file_name;
        if info.name.is_empty() {
            info.name = file_stem(path);
        }
        self.save_password(&id, password)?;
        Ok(info)
    }

    /// Checks a password against an imported certificate.
    pub fn test_stored_cert(&self, c: &Certificate, password: &str) -> anyhow::Result<()> {
        read_pfx(&std::fs::read(self.cert_dir().join(&c.file_name))?, password).map(|_| ())
    }

    /// Loads an imported certificate with its stored password.
    pub fn client_identity(&self, c: &Certificate) -> anyhow::Result<ClientIdentity> {
        let password = self.password(&c.id).map_err(|_| anyhow!("certificate password is not available"))?;
        let bytes = std::fs::read(self.cert_dir().join(&c.file_name))?;
        let pfx = read_pfx(&bytes, &password)?;
        let identity = reqwest::Identity::from_pkcs12_der(&bytes, &password)?;
        let chain = pfx.chain.iter().filter_map(|der| reqwest::Certificate::from_der(der).ok()).collect();
        Ok(ClientIdentity { identity, chain })
    }
}

/// The certificate bound to the request's host. An exact host wins over a
/// wildcard (longest first), and a wildcard over the single certificate
/// imported without a host.
pub fn certificate_for_url<'a>(certs: &'a [Certificate], raw_url: &str) -> Option<&'a Certificate> {
    let host = request_url_host(raw_url);
    if host.is_empty() {
        return None;
    }
    let (mut exact, mut wildcard, mut fallback) = (None, None, None);
    let mut fallback_count = 0;
    let mut wildcard_len = 0;
    for cert in certs {
        let pattern = normalize_certificate_host(&cert.host);
        if pattern.is_empty() {
            fallback_count += 1;
            fallback = fallback.or(Some(cert));
        } else if pattern == host {
            exact = exact.or(Some(cert));
        } else if let Some(suffix) = pattern.strip_prefix('*')
            && suffix.starts_with('.') && host.len() > suffix.len() && host.ends_with(suffix) && pattern.len() > wildcard_len {
                wildcard = Some(cert);
                wildcard_len = pattern.len();
            }
    }
    exact.or(wildcard).or(if fallback_count == 1 { fallback } else { None })
}

fn request_url_host(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    let full = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if !raw.contains("://") {
        format!("https://{raw}")
    } else {
        raw.to_string()
    };
    match reqwest::Url::parse(&full) {
        Ok(u) => u.host_str().unwrap_or("").trim_start_matches('[').trim_end_matches(']').to_lowercase().trim_end_matches('.').into(),
        Err(_) => String::new(),
    }
}

fn normalize_certificate_host(host: &str) -> String {
    let host = host.trim().to_lowercase();
    if host.is_empty() {
        return host;
    }
    let mut h: &str = match host.split_once("://") {
        Some((_, rest)) => rest,
        None => host.trim_start_matches("//"),
    };
    if let Some(i) = h.find(['/', '?', '#']) {
        h = &h[..i];
    }
    if let Some(i) = h.rfind('@') {
        h = &h[i + 1..];
    }
    let h = split_host_port(h).unwrap_or(h);
    h.trim_matches(|c| c == '[' || c == ']').trim_end_matches('.').to_string()
}

/// Go's `net.SplitHostPort`, host part only; None when there is no port.
fn split_host_port(s: &str) -> Option<&str> {
    if let Some(rest) = s.strip_prefix('[') {
        let end = rest.find(']')?;
        return rest[end + 1..].starts_with(':').then(|| &rest[..end]);
    }
    let (host, _) = s.rsplit_once(':')?;
    (!host.contains(':')).then_some(host)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::core::store::tests::temp_store;

    /// A self-signed client certificate in an AES-256 PFX, like Go's Modern2023.
    pub fn make_test_pfx(password: &str) -> Vec<u8> {
        use p12_keystore::{KeyStore, KeyStoreEntry, PrivateKeyChain};
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name.push(rcgen::DnType::CommonName, "Oxide Post Test Client");
        params.distinguished_name.push(rcgen::DnType::OrganizationName, "Oxide Post");
        params.serial_number = Some(rcgen::SerialNumber::from(vec![42]));
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        let chain = vec![p12_keystore::Certificate::from_der(cert.der()).unwrap()];
        let mut ks = KeyStore::new();
        ks.add_entry("client", KeyStoreEntry::PrivateKeyChain(PrivateKeyChain::new(key.serialize_der(), [1u8; 20], chain)));
        ks.writer(password).write().unwrap()
    }

    #[test]
    fn certificate_for_url_prefers_exact_then_wildcard() {
        let c = |id: &str, host: &str| Certificate { id: id.into(), host: host.into(), ..Default::default() };
        let certs = vec![
            c("fallback", ""),
            c("exact", "API.EXAMPLE.COM"),
            c("wildcard", "*.example.com"),
            c("deep", "*.api.example.com"),
            c("with-scheme", "https://secure.example.net:8443/path"),
        ];
        for (url, want) in [
            ("https://api.example.com/users", Some("exact")),
            ("https://v2.api.example.com/users", Some("deep")),
            ("https://other.example.com/users", Some("wildcard")),
            ("secure.example.net/users", Some("with-scheme")),
            ("https://unrelated.test/users", Some("fallback")),
            ("", None),
        ] {
            assert_eq!(certificate_for_url(&certs, url).map(|c| c.id.as_str()), want, "{url}");
        }
        assert!(certificate_for_url(&[c("wildcard", "*.example.com")], "https://unrelated.test").is_none());
        assert!(certificate_for_url(&[c("one", ""), c("two", "")], "https://unrelated.test").is_none());
        assert_eq!(normalize_certificate_host("[::1]:8443"), "::1");
        assert_eq!(normalize_certificate_host("host.test."), "host.test");
    }

    #[test]
    fn pfx_import_and_password() {
        let st = temp_store();
        let path = st.dir().join("client.pfx");
        std::fs::write(&path, make_test_pfx("correct horse")).unwrap();

        let info = st.test_pfx(&path, "correct horse").expect("right password");
        assert_eq!(info.subject, "CN=Oxide Post Test Client,O=Oxide Post");
        assert_eq!(info.issuer, "Oxide Post Test Client");
        assert_eq!(info.serial, "2a");
        assert_eq!(info.name, "client");
        assert_eq!(info.fingerprint.len(), 32 * 3 - 1);
        assert!(info.not_after.ends_with('Z'));
        let err = st.test_pfx(&path, "wrong").unwrap_err();
        assert_eq!(err.to_string(), "could not open the PFX. Check the password and try again");
        std::fs::write(st.dir().join("junk.pfx"), b"not a pfx").unwrap();
        let err = st.test_pfx(&st.dir().join("junk.pfx"), "x").unwrap_err();
        assert_eq!(err.to_string(), "this file is not a valid PFX/P12 certificate");

        let cert = st.import_pfx(&path, "correct horse", " api.example.com ").unwrap();
        assert!(!cert.id.is_empty() && cert.has_password);
        assert_eq!(cert.file_name, format!("{}.pfx", cert.id));
        assert_eq!(cert.host, "api.example.com");
        assert_eq!(cert.name, "Oxide Post Test Client");
        assert!(st.cert_dir().join(&cert.file_name).exists());

        st.test_stored_cert(&cert, "correct horse").unwrap();
        assert!(st.test_stored_cert(&cert, "nope").is_err());
        st.client_identity(&cert).expect("client identity loads");

        let mut d = default_data();
        d.certificates.push(cert.clone());
        assert!(st.delete_certificate(&mut d, &cert.id));
        assert!(d.certificates.is_empty());
        assert!(!st.cert_dir().join(&cert.file_name).exists());
        assert!(st.client_identity(&cert).is_err());
        std::fs::remove_dir_all(st.dir()).ok();
    }
}
