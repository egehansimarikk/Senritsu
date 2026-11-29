use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderName, HeaderValue, ORIGIN};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub const YTM_ORIGIN: &str = "https://music.youtube.com";

/// Core Google / YouTube Music authentication cookie names captured by the one-shot login helper.
pub const REQUIRED_AUTH_COOKIES: &[&str] = &[
    "SAPISID",
    "__Secure-3PAPISID",
    "SID",
    "HSID",
    "SSID",
    "APISID",
    "CONSENT",
    "LOGIN_INFO",
    "__Secure-1PSID",
    "__Secure-3PSID",
    "__Secure-1PAPISID",
    "SOCS",
    "VISITOR_INFO1_LIVE",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthCookies {
    pub cookies: BTreeMap<String, String>,
    pub auth_user: String,
    pub account_label: Option<String>,
    #[serde(default)]
    pub account_handle: Option<String>,
    #[serde(default)]
    pub account_avatar_url: Option<String>,
    #[serde(default)]
    pub is_premium: Option<bool>,
}

impl AuthCookies {
    pub fn new(cookies: BTreeMap<String, String>) -> Self {
        Self {
            cookies,
            auth_user: "0".to_string(),
            account_label: None,
            account_handle: None,
            account_avatar_url: None,
            is_premium: None,
        }
    }

    pub fn is_authenticated(&self) -> bool {
        self.sapisid().is_some()
            && (self.cookies.contains_key("SID") || self.cookies.contains_key("__Secure-3PSID"))
    }

    /// Returns the SAPISID value (preferring `SAPISID`, falling back to `__Secure-3PAPISID`).
    pub fn sapisid(&self) -> Option<&str> {
        self.cookies
            .get("SAPISID")
            .or_else(|| self.cookies.get("__Secure-3PAPISID"))
            .or_else(|| self.cookies.get("__Secure-1PAPISID"))
            .map(String::as_str)
    }

    /// Formats all stored cookies as a standard HTTP `Cookie` header value.
    pub fn to_cookie_header(&self) -> String {
        self.cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Computes YouTube Music's dynamic `SAPISIDHASH` Authorization header:
    /// `SAPISIDHASH {unix_timestamp}_{sha1(f"{unix_timestamp} {sapisid} {origin}")}`
    pub fn build_sapisidhash(&self, origin: &str, unix_secs: u64) -> Option<String> {
        let sapisid = self.sapisid()?;
        let hash = compute_sapisidhash_digest(sapisid, origin, unix_secs);
        Some(format!("SAPISIDHASH {unix_secs}_{hash}"))
    }

    /// Populates `Authorization`, `Cookie`, `Origin`, `X-Origin`, and `X-Goog-AuthUser` headers
    /// when authenticated. In guest mode, no auth headers are attached.
    pub fn apply_headers(&self, headers: &mut HeaderMap) {
        if !self.is_authenticated() {
            return;
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        if let Some(auth_val) = self.build_sapisidhash(YTM_ORIGIN, now)
            && let Ok(hv) = HeaderValue::from_str(&auth_val)
        {
            headers.insert(AUTHORIZATION, hv);
        }

        let cookie_header = self.to_cookie_header();
        if !cookie_header.is_empty()
            && let Ok(hv) = HeaderValue::from_str(&cookie_header)
        {
            headers.insert(COOKIE, hv);
        }

        headers.insert(ORIGIN, HeaderValue::from_static(YTM_ORIGIN));
        headers.insert(
            HeaderName::from_static("x-origin"),
            HeaderValue::from_static(YTM_ORIGIN),
        );
        if let Ok(hv) = HeaderValue::from_str(&self.auth_user) {
            headers.insert(HeaderName::from_static("x-goog-authuser"), hv);
        }
    }
}

pub fn compute_sapisidhash_digest(sapisid: &str, origin: &str, unix_secs: u64) -> String {
    let payload = format!("{unix_secs} {sapisid} {origin}");
    let mut hasher = Sha1::new();
    hasher.update(payload.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_deterministic_sapisidhash() {
        let mut map = BTreeMap::new();
        map.insert("SAPISID".into(), "test_sapisid_value".into());
        map.insert("SID".into(), "test_sid".into());
        let auth = AuthCookies::new(map);
        assert!(auth.is_authenticated());

        let header = auth
            .build_sapisidhash(YTM_ORIGIN, 1_700_000_000)
            .expect("SAPISIDHASH header");
        assert!(header.starts_with("SAPISIDHASH 1700000000_"));
        assert_eq!(header.len(), "SAPISIDHASH 1700000000_".len() + 40);
    }

    #[test]
    fn guest_mode_attaches_no_auth_headers() {
        let auth = AuthCookies::default();
        assert!(!auth.is_authenticated());
        let mut headers = HeaderMap::new();
        auth.apply_headers(&mut headers);
        assert!(!headers.contains_key(AUTHORIZATION));
        assert!(!headers.contains_key(COOKIE));
    }
}
