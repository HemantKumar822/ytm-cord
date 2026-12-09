//! YouTube Music's own InnerTube API, as music.youtube.com calls it (the `WEB_REMIX`
//! client): anonymous request context, visitor data, and the current client version.
//! Parsing lives in `ytm.rs`.
//!
//! Adapted from `grapedjuice/ytm-rs` (GPL-3.0-only).

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::locale::Locale;

const ORIGIN: &str = "https://music.youtube.com";
const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
/// Used until the live version is read from music.youtube.com.
const FALLBACK_VERSION: &str = "1.20261006.10.00";
/// How long a scraped client version (and visitor ID) is trusted before re-reading it.
const REFRESH: Duration = Duration::from_secs(24 * 3600);
/// Accepts YouTube's cookie consent, so anonymous requests get content, not a consent page.
const CONSENT: &str = "SOCS=CAISAiAD";

/// Client version and visitor ID read from music.youtube.com, optionally cached on disk.
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
struct Web {
    version: String,
    visitor_data: String,
    /// Unix seconds when read.
    at: u64,
}

pub struct Api {
    http: reqwest::Client,
    file: Option<PathBuf>,
    web: tokio::sync::Mutex<Option<Web>>,
    /// IANA time zone and its current UTC offset in minutes.
    tz: (String, i32),
    unavailable: std::sync::atomic::AtomicBool,
    /// When reading the page last failed (unix seconds): offline, every call would
    /// otherwise fetch it again first.
    failed_at: std::sync::atomic::AtomicU64,
    /// YouTube's Restricted Mode, asked for in every request.
    restricted: std::sync::atomic::AtomicBool,
    /// The language and country titles and names come in.
    locale: RwLock<Locale>,
}

/// music.youtube.com's "not available in your area" page, served to addresses in a
/// country without YouTube Music: the API then answers with no songs.
#[derive(Debug)]
struct Unavailable;

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("YouTube Music is not available in this region")
    }
}

impl std::error::Error for Unavailable {}

impl Api {
    pub fn new(data_dir: Option<&Path>) -> Self {
        let file = data_dir.map(|dir| dir.join("ytmapi.json"));
        let web = file
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Web>(&b).ok());
        let http = reqwest::Client::builder()
            .gzip(true)
            .build()
            .expect("failed to build reqwest client");
        Self {
            http,
            file,
            web: tokio::sync::Mutex::new(web),
            tz: local_tz(),
            unavailable: Default::default(),
            failed_at: Default::default(),
            restricted: Default::default(),
            locale: Default::default(),
        }
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Restricted Mode: YouTube leaves out explicit songs and what else it finds mature.
    pub fn set_restricted(&self, on: bool) {
        self.restricted.store(on, Relaxed);
    }

    pub fn set_locale(&self, locale: Locale) {
        *self.locale.write().unwrap() = locale;
    }

    pub fn locale(&self) -> Locale {
        *self.locale.read().unwrap()
    }

    /// The cached client version and visitor ID, read from music.youtube.com when
    /// missing, a day old, or `fresh` (a request was refused with the current ones).
    async fn web(&self, fresh: bool) -> Web {
        let mut slot = self.web.lock().await;
        let now = unix_secs();
        let refresh = REFRESH.as_secs();
        let stale = slot.as_ref().is_none_or(|w| {
            fresh || now.saturating_sub(w.at) > refresh || w.visitor_data.is_empty()
        });
        let backing_off = now.saturating_sub(self.failed_at.load(Relaxed)) < 30;
        if stale && !backing_off {
            match self.read_web().await {
                Ok(w) => {
                    if let Some(file) = &self.file {
                        if let Some(dir) = file.parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        let _ = std::fs::write(file, serde_json::to_vec(&w).unwrap_or_default());
                    }
                    *slot = Some(w);
                    self.unavailable.store(false, Relaxed);
                }
                Err(e) if e.is::<Unavailable>() => {
                    log::warn!("{e}");
                    self.unavailable.store(true, Relaxed);
                }
                Err(e) => {
                    log::warn!("couldn't read music.youtube.com: {e:#}");
                    self.failed_at.store(now, Relaxed);
                }
            }
        }
        slot.clone().unwrap_or_else(|| Web {
            version: FALLBACK_VERSION.into(),
            ..Default::default()
        })
    }

    async fn read_web(&self) -> anyhow::Result<Web> {
        let resp = self
            .http
            .get(ORIGIN)
            .header("User-Agent", WEB_UA)
            .header("Cookie", CONSENT)
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?;
        // The visitor ID also arrives as a cookie; the page's ytcfg has it too.
        let cookie = resp.headers().get_all("set-cookie").iter().find_map(|c| {
            let v = c
                .to_str()
                .ok()?
                .strip_prefix("__Secure-YEC=")?
                .split(';')
                .next()?;
            (!v.is_empty()).then(|| v.to_owned())
        });
        let html = resp.text().await?;
        // The full page carries its region; the "not available" one is a short stub.
        if !html.contains("\"INNERTUBE_CONTEXT_GL\"") && html.len() < 100_000 {
            anyhow::bail!(Unavailable);
        }
        let visitor_data = cookie
            .or_else(|| between(&html, "\"VISITOR_DATA\":\"", "\"").map(str::to_owned))
            .ok_or_else(|| anyhow::anyhow!("no visitor data on the page"))?;
        let version = between(&html, "\"INNERTUBE_CLIENT_VERSION\":\"", "\"")
            .or_else(|| between(&html, "\"INNERTUBE_CONTEXT_CLIENT_VERSION\":\"", "\""))
            .unwrap_or(FALLBACK_VERSION)
            .to_owned();
        log::info!("music.youtube.com client {version}");
        Ok(Web {
            version,
            visitor_data,
            at: unix_secs(),
        })
    }

    /// An anonymous visitor ID (the visionOS player needs one too).
    pub async fn visitor_data(&self, fresh: bool) -> anyhow::Result<String> {
        let w = self.web(fresh).await;
        anyhow::ensure!(
            !w.visitor_data.is_empty(),
            "couldn't get a YouTube visitor ID"
        );
        Ok(w.visitor_data)
    }

    /// POST `body` to `/youtubei/v1/<endpoint>`. Anonymous visitor mode only in v1 (`_auth` ignored).
    pub async fn call(&self, endpoint: &str, body: Value, _auth: bool) -> anyhow::Result<Value> {
        match self.call_once(endpoint, &body, false).await {
            Err(e) if is_retryable(&e) => self.retry_anonymous(endpoint, &body, e).await,
            r => r,
        }
    }

    /// Like `call`, in English whatever the configured locale says (its country stays).
    pub async fn call_in_english(
        &self,
        endpoint: &str,
        mut body: Value,
        auth: bool,
    ) -> anyhow::Result<Value> {
        body["context"] = json!({ "client": { "hl": crate::locale::ENGLISH.hl } });
        self.call(endpoint, body, auth).await
    }

    /// YouTube refuses the odd anonymous request (403) too, at random: the same one goes
    /// through a moment later, with the same visitor ID (a new one is refused as often).
    /// So send it again shortly, up to three times, and read music.youtube.com for a
    /// fresh visitor ID and client version only when the request itself looks stale
    /// (400) or for the last try.
    async fn retry_anonymous(
        &self,
        endpoint: &str,
        body: &Value,
        e: anyhow::Error,
    ) -> anyhow::Result<Value> {
        let mut last = e;
        for (i, wait) in [500, 1_500, 3_000].into_iter().enumerate() {
            let stale = last
                .downcast_ref::<ApiError>()
                .is_some_and(|a| a.status == 400);
            let fresh = stale || i == 2;
            log::debug!(
                "{endpoint}: {last:#}; trying again{}",
                if fresh {
                    " with a fresh visitor ID"
                } else {
                    ""
                }
            );
            tokio::time::sleep(Duration::from_millis(wait + unix_ms() % 300)).await;
            match self.call_once(endpoint, body, fresh).await {
                Err(e) if is_retryable(&e) => last = e,
                r => return r,
            }
        }
        Err(last)
    }

    async fn call_once(&self, endpoint: &str, body: &Value, fresh: bool) -> anyhow::Result<Value> {
        let web = self.web(fresh).await;
        anyhow::ensure!(!self.unavailable.load(Relaxed), Unavailable);
        let mut payload = body.clone();
        let shared = self.locale();
        let named = |key: &str| body["context"]["client"][key].as_str().map(str::to_owned);
        let (hl, gl) = (
            named("hl").unwrap_or_else(|| shared.hl.to_owned()),
            named("gl").unwrap_or_else(|| shared.gl.to_owned()),
        );
        payload["context"] = json!({
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": web.version,
                "platform": "DESKTOP",
                "originalUrl": ORIGIN,
                "visitorData": web.visitor_data,
                "hl": hl,
                "gl": gl,
                "timeZone": self.tz.0,
                "utcOffsetMinutes": self.tz.1,
            },
            "request": {"useSsl": true},
            "user": {"lockedSafetyMode": false},
        });
        if self.restricted.load(Relaxed) {
            payload["context"]["user"]["enableSafetyMode"] = true.into();
        }
        let mut req = self
            .http
            .post(format!("{ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false"))
            .header("User-Agent", WEB_UA)
            .header("Origin", ORIGIN)
            .header("X-Origin", ORIGIN)
            .header("Referer", ORIGIN)
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", &web.version)
            .header("Cookie", CONSENT)
            .timeout(Duration::from_secs(15));
        if !web.visitor_data.is_empty() {
            req = req.header("X-Goog-Visitor-Id", &web.visitor_data);
        }
        let resp = req.json(&payload).send().await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_owned));
            anyhow::bail!(ApiError {
                status: status.as_u16(),
                msg: msg.unwrap_or_default(),
            });
        }
        Ok(serde_json::from_str(&text)?)
    }
}

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub msg: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.status, self.msg.is_empty()) {
            (401, _) => f.write_str("YouTube Music requires sign-in (401)"),
            (_, true) => write!(f, "YouTube Music HTTP {}", self.status),
            (_, false) => write!(f, "YouTube Music HTTP {}: {}", self.status, self.msg),
        }
    }
}

impl std::error::Error for ApiError {}

fn is_retryable(e: &anyhow::Error) -> bool {
    match e.downcast_ref::<ApiError>() {
        Some(a) => a.status == 400 || a.status == 403 || a.status == 429 || a.status >= 500,
        None => e
            .downcast_ref::<reqwest::Error>()
            .is_some_and(reqwest::Error::is_timeout),
    }
}

pub fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)?;
    Some(&s[i..i + j])
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The system's IANA time zone and current UTC offset, sent with every request the
/// way the web client does.
fn local_tz() -> (String, i32) {
    let name = localzone::get_local_zone().unwrap_or_else(|| "UTC".into());
    (name, utc_offset_minutes())
}

#[cfg(windows)]
fn utc_offset_minutes() -> i32 {
    #[repr(C)]
    struct SystemTime([u16; 8]);
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: SystemTime,
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: SystemTime,
        daylight_bias: i32,
    }
    unsafe extern "system" {
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }
    // SAFETY: a plain out-parameter struct with the documented layout.
    unsafe {
        let mut info: TimeZoneInformation = std::mem::zeroed();
        match GetTimeZoneInformation(&mut info) {
            1 => -(info.bias + info.standard_bias),
            2 => -(info.bias + info.daylight_bias),
            0 => -info.bias,
            _ => 0,
        }
    }
}

#[cfg(unix)]
fn utc_offset_minutes() -> i32 {
    // SAFETY: localtime_r fills the out-parameter from a valid time_t.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            0
        } else {
            (tm.tm_gmtoff / 60) as i32
        }
    }
}

#[cfg(not(any(windows, unix)))]
fn utc_offset_minutes() -> i32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn between_finds_ytcfg_values() {
        let html = r#"ytcfg.set({"INNERTUBE_CLIENT_VERSION":"1.20261006.10.00","VISITOR_DATA":"Cgt4eXo%3D"});"#;
        assert_eq!(
            between(html, "\"INNERTUBE_CLIENT_VERSION\":\"", "\""),
            Some("1.20261006.10.00")
        );
        assert_eq!(
            between(html, "\"VISITOR_DATA\":\"", "\""),
            Some("Cgt4eXo%3D")
        );
        assert_eq!(between(html, "\"MISSING\":\"", "\""), None);
    }

    #[test]
    fn api_error_formats_clearly() {
        assert_eq!(
            ApiError {
                status: 401,
                msg: String::new()
            }
            .to_string(),
            "YouTube Music requires sign-in (401)"
        );
        assert_eq!(
            ApiError {
                status: 403,
                msg: String::new()
            }
            .to_string(),
            "YouTube Music HTTP 403"
        );
        assert_eq!(
            ApiError {
                status: 400,
                msg: "Bad request".into()
            }
            .to_string(),
            "YouTube Music HTTP 400: Bad request"
        );
    }

    #[test]
    fn api_new_accepts_none_without_disk_io() {
        let api = Api::new(None);
        assert_eq!(api.locale(), crate::locale::ENGLISH);
    }
}
