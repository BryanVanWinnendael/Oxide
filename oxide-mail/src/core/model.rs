//! Everything Oxide Mail keeps between launches. The JSON layout matches the Go
//! version field for field (`configFile`, `mail.Account`, `diskCache`,
//! `mail.Message`), so both builds read the same `config.json` and `cache.json`.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Go writes a nil slice as `null`; read that back as an empty list.
fn nullable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Writes an empty list as `null`, like a nil Go slice.
fn nil_vec<S: Serializer, T: Serialize>(v: &[T], s: S) -> Result<S::Ok, S::Error> {
    if v.is_empty() { s.serialize_none() } else { v.serialize(s) }
}

/// Writes whole floats without a fraction (`14`, not `14.0`), like Go.
fn go_f32<S: Serializer>(v: &f32, s: S) -> Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        s.serialize_i64(*v as i64)
    } else {
        // Go prints the shortest float32 form; f32's Display does the same.
        let shortest: f64 = format!("{v}").parse().unwrap_or(*v as f64);
        s.serialize_f64(shortest)
    }
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}
fn is_false(v: &bool) -> bool {
    !*v
}

/// Go's zero `time.Time`, which is what an unset date marshals to.
pub const GO_ZERO_TIME: &str = "0001-01-01T00:00:00Z";

fn go_time<S: Serializer>(v: &str, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(if v.is_empty() { GO_ZERO_TIME } else { v })
}

/// Reads Go's zero time back as an empty date.
fn de_go_time<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let s: String = nullable(d)?;
    Ok(if s == GO_ZERO_TIME { String::new() } else { s })
}

/// The `config.json` file (Go's `configFile`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default, deserialize_with = "nullable", serialize_with = "nil_vec")]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub active: i32,
    /// The live theme settings. On disk this mirrors the active account's.
    #[serde(default, deserialize_with = "nullable")]
    pub theme: ThemeSettings,
    #[serde(rename = "customThemes", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub custom_themes: Vec<CustomTheme>,
    #[serde(rename = "sharedMailbox", default, skip_serializing_if = "is_false")]
    pub shared_mailbox: bool,
    /// Legacy: moved into the active account on load, never written by Go.
    #[serde(rename = "folderOrder", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub folder_order: Vec<String>,
    /// Legacy single-account format. Go always writes it, as a zero account.
    #[serde(default, deserialize_with = "nullable")]
    pub account: Account,
}

/// Appearance settings (Go's `mail.ThemeSettings`). They belong to the
/// signed-in account.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThemeSettings {
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub compact: bool,
    #[serde(rename = "fontSize", default, serialize_with = "go_f32")]
    pub font_size: f32,
    #[serde(default)]
    pub radius: i32,
    /// "none", "acrylic" or "mica"; empty means none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub debug: bool,
    /// Legacy: the theme (or, older still, the accent) lived here.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preset: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dark: bool,
}

/// A picture placed on the legacy signature canvas. X, Y and Width are
/// percentages of the canvas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SignatureImage {
    #[serde(default)]
    pub data: String,
    #[serde(default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub x: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub y: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub width: f32,
}

/// One mail account (Go's `mail.Account`). On disk the password is
/// DPAPI-encrypted ("dpapi:<base64>"); in memory it is plain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Account {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub signature: String,
    /// The rich-text signature, as MyGo richtext JSON.
    #[serde(rename = "signatureRich", default, skip_serializing_if = "String::is_empty")]
    pub signature_rich: String,
    #[serde(rename = "signatureHtml", default, skip_serializing_if = "String::is_empty")]
    pub signature_html: String,
    #[serde(rename = "signatureImage", default, skip_serializing_if = "String::is_empty")]
    pub signature_image: String,
    #[serde(rename = "signatureImages", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub signature_images: Vec<String>,
    #[serde(rename = "signatureCanvas", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub signature_canvas: Vec<SignatureImage>,
    #[serde(rename = "imap_host", default)]
    pub imap_host: String,
    #[serde(rename = "imap_port", default)]
    pub imap_port: String,
    #[serde(rename = "smtp_host", default)]
    pub smtp_host: String,
    #[serde(rename = "smtp_port", default)]
    pub smtp_port: String,
    #[serde(default)]
    pub password: String,
    /// Go's `omitempty` does nothing on a struct, so this is always written.
    #[serde(default, deserialize_with = "nullable")]
    pub theme: ThemeSettings,
    #[serde(rename = "folderOrder", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub folder_order: Vec<String>,
}

/// A custom theme starts from a built-in palette, then tints the window
/// chrome and optionally paints a soft gradient. The rounded stage stays solid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomTheme {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub background: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub surface: String,
    #[serde(rename = "surfaceBrightness", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub surface_brightness: f32,
    #[serde(rename = "surfaceBrightnessSet", default, skip_serializing_if = "is_false")]
    pub surface_brightness_set: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accent: String,
    #[serde(rename = "accentBrightness", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub accent_brightness: f32,
    #[serde(rename = "accentBrightnessSet", default, skip_serializing_if = "is_false")]
    pub accent_brightness_set: bool,
    #[serde(default)]
    pub gradient: bool,
    #[serde(rename = "gradientPoints", default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub gradient_points: Vec<CustomGradientPoint>,
    #[serde(rename = "gradientOpacity", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub gradient_opacity: f32,
    #[serde(rename = "gradientGrain", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub gradient_grain: f32,
    /// "light", "dark" or "auto".
    #[serde(rename = "gradientMode", default, skip_serializing_if = "String::is_empty")]
    pub gradient_mode: String,
    #[serde(default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub brightness: f32,
    #[serde(rename = "brightnessSet", default, skip_serializing_if = "is_false")]
    pub brightness_set: bool,
    /// "auto", "black" or "white".
    #[serde(rename = "textColor", default, skip_serializing_if = "String::is_empty")]
    pub text_color: String,
    /// The pre-mesh format, shared with Oxide Post.
    #[serde(rename = "gradientFrom", default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(rename = "gradientTo", default, skip_serializing_if = "String::is_empty")]
    pub to: String,
    #[serde(rename = "gradientAngle", default, skip_serializing_if = "is_zero_f32", serialize_with = "go_f32")]
    pub angle: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomGradientPoint {
    #[serde(default)]
    pub color: String,
    #[serde(default, serialize_with = "go_f32")]
    pub x: f32,
    #[serde(default, serialize_with = "go_f32")]
    pub y: f32,
}

/// The `cache.json` file (Go's `diskCache`): messages per account address,
/// then per folder name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CacheFile {
    #[serde(default, deserialize_with = "de_cache", serialize_with = "ser_cache")]
    pub accounts: BTreeMap<String, BTreeMap<String, Vec<Message>>>,
}

type CacheMap = BTreeMap<String, BTreeMap<String, Vec<Message>>>;

fn de_cache<'de, D: Deserializer<'de>>(d: D) -> Result<CacheMap, D::Error> {
    let raw: Option<BTreeMap<String, Option<BTreeMap<String, Option<Vec<Message>>>>>> = Option::deserialize(d)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, v.unwrap_or_default().into_iter().map(|(f, m)| (f, m.unwrap_or_default())).collect()))
        .collect())
}

fn ser_cache<S: Serializer>(m: &CacheMap, s: S) -> Result<S::Ok, S::Error> {
    let view: BTreeMap<&String, BTreeMap<&String, Option<&Vec<Message>>>> = m
        .iter()
        .map(|(k, v)| (k, v.iter().map(|(f, msgs)| (f, (!msgs.is_empty()).then_some(msgs))).collect()))
        .collect();
    view.serialize(s)
}

/// A downloadable part of a message (Go's `mail.Attachment`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    #[serde(default, deserialize_with = "nullable", serialize_with = "nil_vec")]
    pub part: Vec<u32>,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub mime_type: String,
    #[serde(default)]
    pub size: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub encoding: String,
}

/// One row of the message list (Go's `mail.Message`). Go has no JSON tags on
/// most fields, so the keys are the Go field names.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Message {
    #[serde(rename = "UID", default)]
    pub uid: u32,
    /// The folder the row came from; in the shared view, the account address.
    #[serde(rename = "Folder", default)]
    pub folder: String,
    #[serde(rename = "MessageID", default)]
    pub message_id: String,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(rename = "FromName", default)]
    pub from_name: String,
    #[serde(rename = "FromAddr", default)]
    pub from_addr: String,
    #[serde(rename = "To", default, deserialize_with = "nullable", serialize_with = "nil_vec")]
    pub to: Vec<String>,
    #[serde(rename = "Cc", default, deserialize_with = "nullable", serialize_with = "nil_vec")]
    pub cc: Vec<String>,
    #[serde(rename = "Subject", default)]
    pub subject: String,
    /// RFC 3339 with nanoseconds, as Go's time.Time writes it. Empty is Go's
    /// zero time. See [`format_go_time`] and [`parse_go_time`].
    #[serde(rename = "Date", default, serialize_with = "go_time", deserialize_with = "de_go_time")]
    pub date: String,
    #[serde(rename = "Read", default)]
    pub read: bool,
    #[serde(rename = "Flagged", default)]
    pub flagged: bool,
    #[serde(rename = "Body", default)]
    pub body: String,
    #[serde(rename = "BodyErr", default)]
    pub body_err: String,
}

impl Message {
    pub fn timestamp(&self) -> Option<jiff::Timestamp> {
        parse_go_time(&self.date)
    }
}

/// Formats a time like Go's `time.RFC3339Nano`: trailing zeros of the
/// fraction dropped, "Z" for a zero offset.
pub fn format_go_time(z: &jiff::ZonedDateTime) -> String {
    let dt = z.datetime();
    let mut out = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    );
    let nanos = dt.subsec_nanosecond();
    if nanos > 0 {
        let frac = format!("{nanos:09}");
        out.push('.');
        out.push_str(frac.trim_end_matches('0'));
    }
    let secs = z.offset().seconds();
    if secs == 0 {
        out.push('Z');
    } else {
        let sign = if secs < 0 { '-' } else { '+' };
        let a = secs.abs();
        out.push_str(&format!("{sign}{:02}:{:02}", a / 3600, a % 3600 / 60));
    }
    out
}

/// Parses a Go-written time. Go's zero time and empty strings give None.
pub fn parse_go_time(s: &str) -> Option<jiff::Timestamp> {
    if s.is_empty() || s == GO_ZERO_TIME {
        return None;
    }
    s.parse().ok()
}

pub fn new_id(prefix: &str) -> String {
    let b = uuid::Uuid::new_v4();
    let hex: String = b.as_bytes()[..6].iter().map(|x| format!("{x:02x}")).collect();
    format!("{prefix}_{hex}")
}

/// What a fresh install starts with (run.go's initial App).
pub fn default_config() -> Config {
    Config { theme: default_theme_settings(), ..Default::default() }
}

pub fn default_theme_settings() -> ThemeSettings {
    ThemeSettings { theme: "nocturne".into(), font_size: 14.0, radius: 9, ..Default::default() }
}

impl Config {
    pub fn active_index(&self) -> Option<usize> {
        usize::try_from(self.active).ok().filter(|&i| i < self.accounts.len())
    }
    pub fn active_account(&self) -> Option<&Account> {
        self.active_index().map(|i| &self.accounts[i])
    }
    pub fn active_account_mut(&mut self) -> Option<&mut Account> {
        self.active_index().map(|i| &mut self.accounts[i])
    }
    pub fn account_index(&self, email: &str) -> Option<usize> {
        self.accounts.iter().position(|a| a.email == email)
    }

    /// Theme settings belong to the active account; copy the live ones there
    /// (the first half of Go's saveConfig).
    pub fn sync_theme_to_active(&mut self) {
        let theme = self.theme.clone();
        if let Some(a) = self.active_account_mut() {
            a.theme = theme;
        }
    }

    /// The copy Go writes to disk: passwords encrypted with `encrypt`, the
    /// legacy single signature image dropped, theme mirrored into the active
    /// account, legacy fields cleared.
    pub fn for_disk(&self, encrypt: impl Fn(&str) -> String) -> Config {
        let mut out = self.clone();
        out.sync_theme_to_active();
        for a in &mut out.accounts {
            a.password = encrypt(&a.password);
            a.signature_image.clear();
        }
        out.folder_order.clear();
        out.account = Account::default();
        out
    }

    /// Decrypts every stored password in place (loadConfig).
    pub fn decrypt_passwords(&mut self, decrypt: impl Fn(&str) -> String) {
        for a in &mut self.accounts {
            a.password = decrypt(&a.password);
        }
        if !self.account.email.is_empty() {
            self.account.password = decrypt(&self.account.password);
        }
    }
}

/// Built-in theme IDs; they mirror the palettes in the theme catalog.
pub const THEME_PRESET_IDS: [&str; 8] = ["nocturne", "daylight", "slate", "cocoa", "linen", "dusk", "tide", "bloom"];

pub fn is_preset_theme(id: &str) -> bool {
    THEME_PRESET_IDS.contains(&id)
}

pub fn custom_theme_by_id<'a>(themes: &'a [CustomTheme], id: &str) -> Option<&'a CustomTheme> {
    themes.iter().find(|t| t.id == id)
}

/// Whether id names System, a built-in theme, or an existing custom theme.
pub fn valid_theme(id: &str, customs: &[CustomTheme]) -> bool {
    id == "system" || is_preset_theme(id) || custom_theme_by_id(customs, id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_time_format() {
        let z: jiff::ZonedDateTime = "2026-03-04T05:06:07.120+01:00[+01:00]".parse().unwrap();
        assert_eq!(format_go_time(&z), "2026-03-04T05:06:07.12+01:00");
        let z: jiff::ZonedDateTime = "2026-03-04T05:06:07+00:00[UTC]".parse().unwrap();
        assert_eq!(format_go_time(&z), "2026-03-04T05:06:07Z");
        assert!(parse_go_time("2026-03-04T05:06:07.12+01:00").is_some());
        assert!(parse_go_time(GO_ZERO_TIME).is_none());
    }

    #[test]
    fn message_json_matches_go() {
        let m = Message { uid: 7, folder: "INBOX".into(), ..Default::default() };
        let got = serde_json::to_string(&m).unwrap();
        assert_eq!(
            got,
            r#"{"UID":7,"Folder":"INBOX","MessageID":"","FromName":"","FromAddr":"","To":null,"Cc":null,"Subject":"","Date":"0001-01-01T00:00:00Z","Read":false,"Flagged":false,"Body":"","BodyErr":""}"#
        );
        let back: Message = serde_json::from_str(&got).unwrap();
        assert_eq!(back.uid, 7);
        assert!(back.to.is_empty());
    }

    #[test]
    fn active_account_bounds() {
        let mut c = default_config();
        assert!(c.active_account().is_none());
        c.accounts.push(Account { email: "a@b.c".into(), ..Default::default() });
        assert_eq!(c.active_account().unwrap().email, "a@b.c");
        c.active = 3;
        assert!(c.active_account().is_none());
        c.active = -1;
        assert!(c.active_account().is_none());
    }
}
