//! Sender logos (logos.go): the mail list, search results and reader show
//! the sender domain's brand logo in place of the initials avatar, as Apple
//! Mail does. BIMI (Brand Indicators for Message Identification) is the
//! preferred source: a brand publishes an SVG in a DNS TXT record at
//! `default._bimi.<domain>`. When there is no BIMI record we fall back to the
//! domain's favicon. Fetches happen in the background and are cached on disk
//! (`OXIDE_MAIL_LOGOS`, else the data folder's `logos`); anything unusable falls
//! back to the initials avatar.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use gpui::{AsyncApp, Image, ImageFormat, WeakEntity};
use image::{DynamicImage, RgbaImage};

use crate::ui::MainView;

/// How many logos load at once (logoFetchSlots).
const FETCH_SLOTS: usize = 4;
/// The most a logo download may be (io.LimitReader 512 KiB).
const LOGO_LIMIT: u64 = 512 << 10;
const PNG_SIGNATURE: &[u8] = &[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Status {
    Queued,
    Ready,
    Failed,
}

/// A loaded logo: the bytes and whether they are a BIMI SVG.
#[derive(Clone, Default)]
pub struct Asset {
    png: Vec<u8>,
    svg: Vec<u8>,
}

struct Entry {
    status: Status,
    image: Option<(Arc<Image>, bool)>,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<String, Entry>,
    queue: VecDeque<(String, PathBuf)>,
    active: usize,
}

/// The logo cache (logoCache). Lives on the UI thread; loads run on the
/// background executor and report back through `cx`.
#[derive(Clone)]
pub struct Logos {
    inner: Rc<RefCell<Inner>>,
    cx: AsyncApp,
    view: WeakEntity<MainView>,
}

impl Logos {
    pub fn new(cx: AsyncApp, view: WeakEntity<MainView>) -> Logos {
        Logos { inner: Rc::default(), cx, view }
    }

    /// senderLogo: the cached logo for `addr`'s domain and whether it is a
    /// vector, starting a background load the first time it is seen. `None`
    /// while queued, failed, or when the domain keeps its initials.
    pub fn get(&self, addr: &str, dir: impl FnOnce() -> PathBuf) -> Option<(Arc<Image>, bool)> {
        let domain = sender_domain(addr);
        if domain.is_empty() || is_personal_domain(&domain) {
            return None;
        }
        let mut inner = self.inner.borrow_mut();
        match inner.entries.get(&domain) {
            Some(e) => e.image.clone(),
            None => {
                inner.entries.insert(domain.clone(), Entry { status: Status::Queued, image: None });
                inner.queue.push_back((domain, dir()));
                drop(inner);
                self.pump();
                None
            }
        }
    }

    /// Starts queued loads while a fetch slot is free.
    fn pump(&self) {
        loop {
            let next = {
                let mut inner = self.inner.borrow_mut();
                if inner.active >= FETCH_SLOTS {
                    return;
                }
                let Some(next) = inner.queue.pop_front() else { return };
                inner.active += 1;
                next
            };
            let this = self.clone();
            self.cx
                .spawn(async move |cx| {
                    this.load(next.0, next.1, cx).await;
                    this.inner.borrow_mut().active -= 1;
                    this.pump();
                })
                .detach();
        }
    }

    /// loadLogo: prefers a cached BIMI logo, then shows a cached favicon,
    /// then looks for BIMI, and finally fetches the favicon when neither
    /// exists.
    async fn load(&self, domain: String, dir: PathBuf, cx: &mut AsyncApp) {
        let (d, p) = (domain.clone(), dir.clone());
        let cached = cx
            .background_executor()
            .spawn(async move {
                if let Some(svg) = read_logo_cache(&p, &d, "svg").filter(|s| svg_ok(s)) {
                    return (Some(Asset { svg, png: vec![] }), true);
                }
                (read_logo_cache(&p, &d, "png").map(|png| Asset { png, svg: vec![] }), false)
            })
            .await;
        let have_favicon = match cached {
            (Some(asset), true) => {
                self.finish(&domain, asset, Status::Ready, cx);
                return;
            }
            (Some(asset), false) => {
                self.finish(&domain, asset, Status::Ready, cx);
                true
            }
            _ => false,
        };
        let d = domain.clone();
        let fetched = cx
            .background_executor()
            .spawn(async move {
                if let Some(svg) = fetch_bimi_logo(&d) {
                    write_logo_cache(&dir, &d, "svg", &svg);
                    return Some((Asset { svg, png: vec![] }, Status::Ready));
                }
                if have_favicon {
                    return None;
                }
                let png = fetch_favicon_image(&d).and_then(|img| encode_logo_png(&img));
                Some(match png {
                    Some(png) => {
                        write_logo_cache(&dir, &d, "png", &png);
                        (Asset { png, svg: vec![] }, Status::Ready)
                    }
                    None => (Asset::default(), Status::Failed),
                })
            })
            .await;
        if let Some((asset, status)) = fetched {
            self.finish(&domain, asset, status, cx);
        }
    }

    /// finishLogo: stores the new source (a BIMI logo replaces a favicon
    /// shown earlier) and redraws when there is something to show.
    fn finish(&self, domain: &str, asset: Asset, status: Status, cx: &mut AsyncApp) {
        {
            let mut inner = self.inner.borrow_mut();
            let Some(e) = inner.entries.get_mut(domain) else { return };
            e.status = status;
            e.image = if !asset.svg.is_empty() {
                Some((Arc::new(Image::from_bytes(ImageFormat::Svg, asset.svg)), true))
            } else if !asset.png.is_empty() {
                Some((Arc::new(Image::from_bytes(ImageFormat::Png, asset.png)), false))
            } else {
                e.status = Status::Failed;
                None
            };
            if e.status != Status::Ready {
                return;
            }
        }
        let _ = self.view.update(cx, |_, cx| cx.notify());
    }
}

// ------------------------------------------------------------- network ---

static CLIENT: LazyLock<Option<reqwest::blocking::Client>> = LazyLock::new(|| {
    reqwest::blocking::Client::builder().timeout(Duration::from_secs(7)).build().ok()
});

/// logoGet: an HTTPS GET to a public host, at most `limit` bytes.
pub fn http_get(raw_url: &str, https_only: bool, limit: u64) -> Option<Vec<u8>> {
    let url = reqwest::Url::parse(raw_url).ok()?;
    let scheme_ok = url.scheme().eq_ignore_ascii_case("https") || (!https_only && url.scheme().eq_ignore_ascii_case("http"));
    if !scheme_ok || !safe_logo_host(url.host_str()?) {
        return None;
    }
    let resp = CLIENT
        .as_ref()?
        .get(url)
        .header("User-Agent", "Mozilla/5.0 (compatible; OxideMail/1.0)")
        .header("Accept", "image/*,*/*;q=0.8")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let mut data = Vec::new();
    resp.take(limit).read_to_end(&mut data).ok()?;
    (!data.is_empty()).then_some(data)
}

fn logo_get(raw_url: &str) -> Option<Vec<u8>> {
    http_get(raw_url, true, LOGO_LIMIT)
}

/// fetchBIMILogo: the domain's BIMI SVG, if one is published and parses.
fn fetch_bimi_logo(domain: &str) -> Option<Vec<u8>> {
    for record in lookup_txt(&format!("default._bimi.{domain}"), Duration::from_secs(3)) {
        let url = bimi_logo_url(&record);
        if url.is_empty() {
            continue;
        }
        let Some(mut data) = logo_get(&url) else { continue };
        if data.len() > 2 && data[0] == 0x1f && data[1] == 0x8b {
            match usvg::decompress_svgz(&data) {
                Ok(d) if d.len() as u64 <= LOGO_LIMIT => data = d,
                _ => continue,
            }
        }
        if svg_ok(&data) {
            return Some(data);
        }
    }
    None
}

/// Whether the SVG renderer understands the data (ui.ParseSVG).
fn svg_ok(data: &[u8]) -> bool {
    usvg::Tree::from_data(data, &usvg::Options::default()).is_ok()
}

/// bimiLogoURL: the HTTPS logo URL of a BIMI TXT record, or "". The record
/// looks like "v=BIMI1; l=https://example.com/logo.svg; a=...".
pub fn bimi_logo_url(record: &str) -> String {
    let (mut version, mut logo) = (String::new(), String::new());
    for part in record.split(';') {
        let part = part.trim();
        let Some((key, value)) = part.split_once('=') else { continue };
        match key.trim().to_lowercase().as_str() {
            "v" => version = value.trim().to_uppercase(),
            "l" => logo = value.trim().to_string(),
            _ => {}
        }
    }
    if !version.is_empty() && version != "BIMI1" {
        return String::new();
    }
    if !logo.to_lowercase().starts_with("https://") {
        return String::new();
    }
    logo
}

/// The TXT records of `name` (net.LookupTXT), with Go's 3 second limit.
#[cfg(windows)]
fn lookup_txt(name: &str, timeout: Duration) -> Vec<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let name = name.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(dns_txt(&name));
    });
    rx.recv_timeout(timeout).unwrap_or_default()
}

#[cfg(not(windows))]
fn lookup_txt(_name: &str, _timeout: Duration) -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
fn dns_txt(name: &str) -> Vec<String> {
    use windows_sys::Win32::NetworkManagement::Dns::*;
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let mut out = Vec::new();
    // SAFETY: DnsQuery_W fills a record list we only read and then free;
    // the W variant returns DNS_RECORDW nodes behind the DNS_RECORDA type.
    unsafe {
        let mut list: *mut DNS_RECORDA = std::ptr::null_mut();
        let rc = DnsQuery_W(wide.as_ptr(), DNS_TYPE_TEXT, DNS_QUERY_STANDARD, std::ptr::null_mut(), &mut list, std::ptr::null_mut());
        if rc != 0 || list.is_null() {
            return out;
        }
        let mut rec = list as *const DNS_RECORDW;
        while !rec.is_null() {
            let r = &*rec;
            if r.wType == DNS_TYPE_TEXT {
                let txt = &r.Data.TXT;
                let arr = txt.pStringArray.as_ptr();
                let mut s = String::new();
                for i in 0..txt.dwStringCount as usize {
                    let p = *arr.add(i);
                    if p.is_null() {
                        continue;
                    }
                    let mut n = 0;
                    while *p.add(n) != 0 {
                        n += 1;
                    }
                    s.push_str(&String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                }
                out.push(s);
            }
            rec = r.pNext;
        }
        DnsFree(list as *const _, DnsFreeRecordList);
    }
    out
}

/// fetchFaviconImage: /favicon.ico then /favicon.png on the domain and its
/// www twin.
fn fetch_favicon_image(domain: &str) -> Option<DynamicImage> {
    let mut hosts = vec![domain.to_string()];
    match domain.strip_prefix("www.") {
        Some(h) if !h.is_empty() => hosts.push(h.to_string()),
        Some(_) => {}
        None => hosts.push(format!("www.{domain}")),
    }
    for host in hosts {
        for path in ["/favicon.ico", "/favicon.png"] {
            let Some(data) = logo_get(&format!("https://{host}{path}")) else { continue };
            if let Some(img) = decode_logo(&data) {
                return Some(img);
            }
        }
    }
    None
}

/// safeLogoHost keeps a BIMI or favicon URL from reaching local and private
/// addresses, where a crafted record could probe the machine's network.
pub fn safe_logo_host(host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return !match ip {
            IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local() || v.is_unspecified(),
            IpAddr::V6(v) => {
                let seg = v.segments()[0];
                v.is_loopback()
                    || v.is_unspecified()
                    || (seg & 0xfe00) == 0xfc00 // unique local (private)
                    || (seg & 0xffc0) == 0xfe80 // link-local unicast
                    || (seg & 0xff0f) == 0xff02 // link-local multicast
                    || v.to_ipv4_mapped().is_some_and(|m| m.is_private() || m.is_loopback() || m.is_link_local() || m.is_unspecified())
            }
        };
    }
    let host = host.trim_end_matches('.').to_lowercase();
    host != "localhost" && !host.ends_with(".local")
}

// ---------------------------------------------------------- decoding ---

pub fn decode_logo(data: &[u8]) -> Option<DynamicImage> {
    if is_ico(data)
        && let Some(img) = decode_ico(data)
    {
        return Some(img);
    }
    let fmt = image::guess_format(data).ok()?;
    if !matches!(
        fmt,
        image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::Gif
            | image::ImageFormat::Bmp
            | image::ImageFormat::WebP
            | image::ImageFormat::Ico
    ) {
        return None;
    }
    image::load_from_memory_with_format(data, fmt).ok()
}

fn encode_logo_png(img: &DynamicImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn u16le(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32le(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

pub fn is_ico(data: &[u8]) -> bool {
    data.len() >= 6 && u16le(data, 0) == 0 && u16le(data, 2) == 1 && u16le(data, 4) > 0
}

/// decodeICO: the best (largest) image in a Windows icon file, including
/// PNG-compressed entries and the usual 24/32bpp BMP entries.
pub fn decode_ico(data: &[u8]) -> Option<DynamicImage> {
    if !is_ico(data) {
        return None;
    }
    let count = u16le(data, 4) as usize;
    let (mut best_w, mut best_h, mut best_off, mut best_size) = (0usize, 0usize, 0usize, 0usize);
    for i in 0..count {
        let p = 6 + i * 16;
        if p + 16 > data.len() {
            break;
        }
        let w = if data[p] == 0 { 256 } else { data[p] as usize };
        let h = if data[p + 1] == 0 { 256 } else { data[p + 1] as usize };
        let size = u32le(data, p + 8) as usize;
        let off = u32le(data, p + 12) as usize;
        if size == 0 || off > data.len() || size > data.len() - off {
            continue;
        }
        if w * h > best_w * best_h {
            (best_w, best_h, best_off, best_size) = (w, h, off, size);
        }
    }
    if best_size == 0 {
        return None;
    }
    let blob = &data[best_off..best_off + best_size];
    if blob.starts_with(PNG_SIGNATURE) {
        return image::load_from_memory_with_format(blob, image::ImageFormat::Png).ok();
    }
    decode_ico_bitmap(blob)
}

fn decode_ico_bitmap(b: &[u8]) -> Option<DynamicImage> {
    if b.len() < 40 {
        return None;
    }
    let hdr = u32le(b, 0) as usize;
    if hdr < 40 || hdr > b.len() {
        return None;
    }
    let w = u32le(b, 4) as i32;
    let mut h = u32le(b, 8) as i32;
    let bpp = u16le(b, 14) as usize;
    let compression = u32le(b, 16);
    if w <= 0 || w > 1024 || h == 0 {
        return None;
    }
    h = h.abs() / 2;
    if h <= 0 || h > 1024 {
        return None;
    }
    if (compression != 0 && compression != 3) || (bpp != 24 && bpp != 32) {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let pixel_off = hdr + if compression == 3 { 12 } else { 0 };
    let xor_stride = (w * bpp).div_ceil(32) * 4;
    let xor_size = xor_stride * h;
    if pixel_off + xor_size > b.len() {
        return None;
    }
    let and_stride = w.div_ceil(32) * 4;
    let and_off = pixel_off + xor_size;
    let has_mask = and_off + and_stride * h <= b.len();
    let has_alpha = bpp == 32 && (3..xor_size).step_by(4).any(|i| b[pixel_off + i] != 0);
    let mask_bit = |row: usize, x: usize| {
        let i = and_off + row * and_stride + x / 8;
        i < b.len() && b[i] & (0x80 >> (x % 8)) != 0
    };
    let mut img = RgbaImage::new(w as u32, h as u32);
    for y in 0..h {
        let src_y = h - 1 - y; // ICO bitmaps are bottom-up.
        let row = pixel_off + src_y * xor_stride;
        for x in 0..w {
            let s = row + x * (bpp / 8);
            let (bl, g, r) = (b[s], b[s + 1], b[s + 2]);
            let mut a = if bpp == 32 && has_alpha { b[s + 3] } else { 255 };
            if has_mask && mask_bit(src_y, x) {
                a = 0;
            }
            img.put_pixel(x as u32, y as u32, image::Rgba([r, g, bl, a]));
        }
    }
    Some(DynamicImage::ImageRgba8(img))
}

// ----------------------------------------------------------- domains ---

/// senderDomain: the lower-case host of an address, or "" for anything that
/// is not a plausible public domain.
pub fn sender_domain(addr: &str) -> String {
    let Some(at) = addr.rfind('@') else { return String::new() };
    if at == addr.len() - 1 {
        return String::new();
    }
    let domain = addr[at + 1..].trim().to_lowercase();
    let domain = domain.strip_suffix('.').unwrap_or(&domain).to_string();
    if !valid_domain(&domain) {
        return String::new();
    }
    domain
}

pub fn valid_domain(domain: &str) -> bool {
    if domain.len() < 4 || domain.len() > 253 || domain.parse::<IpAddr>().is_ok() {
        return false;
    }
    if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return false;
    }
    for label in domain.split('.') {
        let b = label.as_bytes();
        if b.is_empty() || b.len() > 63 || b[0] == b'-' || b[b.len() - 1] == b'-' {
            return false;
        }
        if !b.iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') {
            return false;
        }
    }
    domain.rfind('.').is_some_and(|dot| domain.len() - dot - 1 >= 2)
}

/// Free and personal mail providers: their favicon is the provider's, not
/// the sender's company, so these keep their initials.
const PERSONAL_DOMAINS: &[&str] = &[
    "gmail.com", "googlemail.com",
    "outlook.com", "outlook.be", "hotmail.com", "hotmail.be",
    "live.com", "live.be", "msn.com",
    "icloud.com", "me.com", "mac.com",
    "aol.com", "aol.be",
    "yahoo.com", "yahoo.be", "yahoo.co.uk", "yahoo.fr",
    "yahoo.de", "yahoo.es", "yahoo.it", "yahoo.nl",
    "ymail.com", "rocketmail.com",
    "gmx.com", "gmx.net", "gmx.de", "gmx.at",
    "web.de", "t-online.de",
    "mail.ru", "yandex.ru", "yandex.com",
    "protonmail.com", "proton.me", "pm.me",
    "tutanota.com", "tuta.io",
    "zoho.com", "fastmail.com", "hey.com",
    "skynet.be", "skylnet.be", "telenet.be",
    "proximus.be", "scarlet.be", "edpnet.be", "base.be",
    "example.com", "example.org", "example.net",
    "localhost",
];

pub fn is_personal_domain(domain: &str) -> bool {
    PERSONAL_DOMAINS.contains(&domain)
        || [".local", ".localhost", ".invalid", ".test", ".example"].iter().any(|s| domain.ends_with(s))
}

// ------------------------------------------------------------- cache ---

fn logo_cache_path(dir: &Path, domain: &str, ext: &str) -> Option<PathBuf> {
    (!dir.as_os_str().is_empty() && valid_domain(domain)).then(|| dir.join(format!("{domain}.{ext}")))
}

fn read_logo_cache(dir: &Path, domain: &str, ext: &str) -> Option<Vec<u8>> {
    let data = std::fs::read(logo_cache_path(dir, domain, ext)?).ok()?;
    let ok = match ext {
        "png" => data.starts_with(PNG_SIGNATURE),
        "svg" => data.windows(4).any(|w| w == b"<svg"),
        _ => true,
    };
    (ok && !data.is_empty()).then_some(data)
}

fn write_logo_cache(dir: &Path, domain: &str, ext: &str, data: &[u8]) {
    let Some(path) = logo_cache_path(dir, domain, ext) else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    if std::fs::write(&tmp, data).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sender_domains() {
        for (addr, want) in [
            ("billing@amazon.com.be", "amazon.com.be"),
            ("No-reply@GitHub.com", "github.com"),
            ("info@sub.example.co.uk", "sub.example.co.uk"),
            ("a@Example.COM.", "example.com"),
            ("a@127.0.0.1", ""),
            ("a@localhost", ""),
            ("a@foo..bar", ""),
            ("a@foo_bar.com", ""),
            ("a@-bad.com", ""),
            ("a@foo.c", ""),
            ("no-at-sign", ""),
            ("trailing@", ""),
        ] {
            assert_eq!(sender_domain(addr), want, "{addr}");
        }
    }

    #[test]
    fn personal_domains() {
        for d in ["gmail.com", "outlook.com", "skynet.be", "skylnet.be", "example.com", "box.local"] {
            assert!(is_personal_domain(d), "{d}");
        }
        for d in ["amazon.com.be", "github.com", "ypto.be"] {
            assert!(!is_personal_domain(d), "{d}");
        }
    }

    #[test]
    fn bimi_urls() {
        for (record, want) in [
            ("v=BIMI1; l=https://example.com/logo.svg; a=https://example.com/vmc.pem", "https://example.com/logo.svg"),
            ("v=bimi1;l=https://cdn.example.com/a.svg", "https://cdn.example.com/a.svg"),
            ("l=https://example.com/logo.svg", "https://example.com/logo.svg"),
            ("v=BIMI2; l=https://example.com/logo.svg", ""),
            ("v=BIMI1; l=http://example.com/logo.svg", ""),
            ("v=BIMI1; l=", ""),
            ("v=BIMI1; a=https://example.com/vmc.pem", ""),
            ("", ""),
        ] {
            assert_eq!(bimi_logo_url(record), want, "{record}");
        }
    }

    #[test]
    fn safe_hosts() {
        for (host, want) in [
            ("example.com", true),
            ("cdn.example.com", true),
            ("localhost", false),
            ("localhost.", false),
            ("box.local", false),
            ("127.0.0.1", false),
            ("10.0.0.8", false),
            ("169.254.169.254", false),
            ("::1", false),
            ("", false),
        ] {
            assert_eq!(safe_logo_host(host), want, "{host}");
        }
    }

    fn make_ico(w: u8, h: u8, blob: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 22];
        out[2] = 1;
        out[4] = 1;
        out[6] = w;
        out[7] = h;
        out[10] = 1;
        out[12] = 32;
        out[14..18].copy_from_slice(&(blob.len() as u32).to_le_bytes());
        out[18..22].copy_from_slice(&22u32.to_le_bytes());
        out.extend_from_slice(blob);
        out
    }

    fn make_bmp_ico(w: u32, h: u32, bpp: u16, pixels: &[u8], mask: &[u8]) -> Vec<u8> {
        let mut hdr = vec![0u8; 40];
        hdr[0..4].copy_from_slice(&40u32.to_le_bytes());
        hdr[4..8].copy_from_slice(&w.to_le_bytes());
        hdr[8..12].copy_from_slice(&(h * 2).to_le_bytes());
        hdr[12..14].copy_from_slice(&1u16.to_le_bytes());
        hdr[14..16].copy_from_slice(&bpp.to_le_bytes());
        hdr.extend_from_slice(pixels);
        hdr.extend_from_slice(mask);
        make_ico(w as u8, h as u8, &hdr)
    }

    fn px(img: &DynamicImage, x: u32, y: u32) -> [u8; 4] {
        let p = img.to_rgba8().get_pixel(x, y).0;
        // Go compares premultiplied colors: transparent is all zero.
        if p[3] == 0 { [0; 4] } else { p }
    }

    #[test]
    fn decode_ico_32bit() {
        let pixels = [255, 0, 0, 255, 255, 255, 255, 0, 0, 0, 255, 255, 0, 255, 0, 255];
        let img = decode_ico(&make_bmp_ico(2, 2, 32, &pixels, &[])).unwrap();
        assert_eq!((img.width(), img.height()), (2, 2));
        assert_eq!(px(&img, 0, 0), [255, 0, 0, 255]);
        assert_eq!(px(&img, 1, 0), [0, 255, 0, 255]);
        assert_eq!(px(&img, 0, 1), [0, 0, 255, 255]);
        assert_eq!(px(&img, 1, 1), [0, 0, 0, 0]);
    }

    #[test]
    fn decode_ico_24bit_mask() {
        let pixels = [0, 0, 255, 0, 255, 0, 0, 0];
        let img = decode_ico(&make_bmp_ico(2, 1, 24, &pixels, &[0x40, 0, 0, 0])).unwrap();
        assert_eq!(px(&img, 0, 0), [255, 0, 0, 255]);
        assert_eq!(px(&img, 1, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn decode_ico_png_entry() {
        let src = DynamicImage::ImageRgba8(RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 255])));
        let png = encode_logo_png(&src).unwrap();
        let img = decode_ico(&make_ico(1, 1, &png)).unwrap();
        assert_eq!(px(&img, 0, 0), [10, 20, 30, 255]);
    }

    #[test]
    fn decode_logo_rejects_garbage() {
        assert!(decode_logo(b"not an image").is_none());
    }

    #[test]
    fn cache_round_trip() {
        let dir = std::env::temp_dir().join(format!("oxide-mail-logos-{}", std::process::id()));
        write_logo_cache(&dir, "github.com", "svg", b"<svg xmlns='http://www.w3.org/2000/svg'/>");
        assert!(read_logo_cache(&dir, "github.com", "svg").is_some());
        write_logo_cache(&dir, "github.com", "png", b"not a png");
        assert!(read_logo_cache(&dir, "github.com", "png").is_none());
        assert!(logo_cache_path(&dir, "a@b", "png").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
