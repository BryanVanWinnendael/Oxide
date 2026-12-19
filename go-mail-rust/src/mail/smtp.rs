//! Delivery over SMTP: implicit TLS on port 465, otherwise plain with
//! STARTTLS when the server offers it, as the Go app did.

use std::time::Duration;

use anyhow::{Result, anyhow};
use lettre::address::Envelope;
use lettre::message::Mailboxes;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{Address, SmtpTransport, Transport};

use super::Account;

/// Parses a recipient list as "a@x, Name <b@y>".
pub(crate) fn parse_recipients(to: &str) -> Result<Vec<Address>> {
    let list: Mailboxes = to.trim().parse().map_err(|_| anyhow!("invalid recipient {to:?}"))?;
    let addrs: Vec<Address> = list.into_iter().map(|m| m.email).collect();
    if addrs.is_empty() {
        return Err(anyhow!("invalid recipient {to:?}"));
    }
    Ok(addrs)
}

/// Delivers a raw message to the recipients in `to` (To, Cc and Bcc joined
/// by commas). Blocking.
pub fn send(a: &Account, to: &str, raw: &[u8]) -> Result<()> {
    let rcpts = parse_recipients(to)?;
    let host = a.smtp_host.trim();
    let mut port = a.smtp_port.trim();
    if port.is_empty() {
        port = "587";
    }
    let addr = format!("{host}:{port}");
    let port_num: u16 = port.parse().map_err(|_| anyhow!("invalid port {port:?}"))?;
    let from: Address = a.email.trim().parse().map_err(|e| anyhow!("invalid sender {:?}: {e}", a.email))?;
    let envelope = Envelope::new(Some(from), rcpts)?;

    let params = TlsParameters::new(host.to_string())?;
    let tls = if port == "465" { Tls::Wrapper(params) } else { Tls::Opportunistic(params) };
    let mut builder = SmtpTransport::builder_dangerous(host)
        .port(port_num)
        .tls(tls)
        .timeout(Some(Duration::from_secs(60)));
    if !a.password.is_empty() {
        builder = builder
            .credentials(Credentials::new(a.email.clone(), a.password.clone()))
            .authentication(vec![Mechanism::Plain, Mechanism::Login]);
    }
    let transport = builder.build();
    transport.send_raw(&envelope, raw).map_err(|e| {
        let msg = e.to_string();
        let lower = msg.to_lowercase();
        if e.is_tls() {
            anyhow!("TLS failed: {msg}")
        } else if lower.contains("auth") || lower.contains("credential") || lower.contains("535") {
            anyhow!("SMTP login failed: {msg}")
        } else if e.is_transient() || e.is_permanent() {
            anyhow!("{msg}")
        } else {
            anyhow!("cannot reach {addr}: {msg}")
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipients() {
        let r = parse_recipients("bob@example.com, \"Carol C\" <carol@example.com>").unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[1].to_string(), "carol@example.com");
        assert!(parse_recipients("").is_err());
        assert!(parse_recipients("not an address").is_err());
    }

    #[test]
    fn invalid_recipient_fails_before_network() {
        let err = send(&Account::default(), "nope", b"x").unwrap_err();
        assert_eq!(err.to_string(), "invalid recipient \"nope\"");
    }
}
