//! HTTP client construction and a SQLite-backed response cache with ETag revalidation and
//! offline fallback. Shared by the GitHub and GameBanana clients.

use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{ETAG, HeaderMap, HeaderValue, IF_NONE_MATCH};
use reqwest::{Client, StatusCode};
use summ_core::{Result, SummError, now_unix};
use summ_database::Database;

/// User agent sent with every request.
pub fn user_agent() -> String {
    format!("SUMM/{} (Smash Ultimate Mod Manager)", env!("CARGO_PKG_VERSION"))
}

/// Builds the HTTP client: rustls, gzip, HTTPS-only redirects.
pub fn build_client() -> Result<Client> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            attempt.error("too many redirects")
        } else if attempt.url().scheme() != "https" {
            attempt.error("refusing to follow a redirect to a non-HTTPS URL")
        } else {
            attempt.follow()
        }
    });
    Client::builder()
        .user_agent(user_agent())
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .redirect(policy)
        .https_only(true)
        .build()
        .map_err(|e| SummError::Network(format!("could not create HTTP client: {e}")))
}

pub fn network_error(e: reqwest::Error) -> SummError {
    if e.is_timeout() {
        SummError::Network("the request timed out".into())
    } else if e.is_connect() {
        SummError::Network("could not connect (are you offline?)".into())
    } else if let Some(status) = e.status() {
        SummError::Http { status: status.as_u16(), message: e.to_string() }
    } else {
        SummError::Network(e.to_string())
    }
}

/// A body returned by [`CachedHttp::get_text`].
#[derive(Clone, Debug)]
pub struct Fetched {
    pub body: String,
    /// Served from the cache without contacting the server.
    pub from_cache: bool,
    /// The server could not be reached; this is an expired cached copy.
    pub stale: bool,
    pub fetched_at: i64,
}

const MAX_BODY: usize = 16 * 1024 * 1024;

pub struct CachedHttp {
    pub client: Client,
    pub db: Arc<Database>,
}

impl CachedHttp {
    pub fn new(client: Client, db: Arc<Database>) -> Self {
        CachedHttp { client, db }
    }

    /// GETs `url` as text. Responses younger than `ttl` seconds come from the cache; older ones
    /// are revalidated with `If-None-Match`. When the network fails, an expired cached copy is
    /// returned with `stale = true`.
    pub async fn get_text(&self, url: &str, ttl: i64, headers: HeaderMap) -> Result<Fetched> {
        let cached = self.db.cache_get(url)?;
        let now = now_unix();
        if let Some((body, _, at)) = &cached {
            if ttl > 0 && now - at < ttl {
                return Ok(Fetched { body: body.clone(), from_cache: true, stale: false, fetched_at: *at });
            }
        }
        match self.fetch(url, headers, cached.as_ref().and_then(|c| c.1.clone())).await {
            Ok(None) => {
                let (body, _, _) = cached.expect("304 only with a cached etag");
                self.db.cache_touch(url)?;
                Ok(Fetched { body, from_cache: true, stale: false, fetched_at: now })
            }
            Ok(Some((body, etag))) => {
                self.db.cache_put(url, &body, etag.as_deref())?;
                Ok(Fetched { body, from_cache: false, stale: false, fetched_at: now })
            }
            Err(e) => match cached {
                Some((body, _, at)) if e.is_transient() || matches!(e, SummError::Http { status: 403, .. }) => {
                    tracing::warn!("using cached copy of {url}: {e}");
                    Ok(Fetched { body, from_cache: true, stale: true, fetched_at: at })
                }
                _ => Err(e),
            },
        }
    }

    /// `Ok(None)` means 304 Not Modified.
    async fn fetch(&self, url: &str, mut headers: HeaderMap, etag: Option<String>) -> Result<Option<(String, Option<String>)>> {
        if let Some(tag) = etag {
            if let Ok(v) = HeaderValue::from_str(&tag) {
                headers.insert(IF_NONE_MATCH, v);
            }
        }
        let resp = self.client.get(url).headers(headers).send().await.map_err(network_error)?;
        let status = resp.status();
        if status == StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        if !status.is_success() {
            let remaining = resp.headers().get("x-ratelimit-remaining").and_then(|v| v.to_str().ok()).map(str::to_string);
            let reset = resp.headers().get("x-ratelimit-reset").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<i64>().ok());
            let message = if remaining.as_deref() == Some("0") {
                let mins = reset.map(|r| ((r - now_unix()).max(0) + 59) / 60).unwrap_or(60);
                format!("rate limit reached; try again in about {mins} minute(s)")
            } else {
                status.canonical_reason().unwrap_or("request failed").to_string()
            };
            return Err(SummError::Http { status: status.as_u16(), message });
        }
        if resp.content_length().is_some_and(|l| l as usize > MAX_BODY) {
            return Err(SummError::Network("response too large".into()));
        }
        let etag = resp.headers().get(ETAG).and_then(|v| v.to_str().ok()).map(str::to_string);
        let bytes = resp.bytes().await.map_err(network_error)?;
        if bytes.len() > MAX_BODY {
            return Err(SummError::Network("response too large".into()));
        }
        let body = String::from_utf8(bytes.to_vec()).map_err(|_| SummError::Network("response is not valid UTF-8".into()))?;
        Ok(Some((body, etag)))
    }

    /// Downloads a small binary resource (images) without caching it in the database.
    pub async fn get_bytes(&self, url: &str, limit: usize) -> Result<Vec<u8>> {
        let resp = self.client.get(url).send().await.map_err(network_error)?;
        let status = resp.status();
        if !status.is_success() {
            return Err(SummError::Http { status: status.as_u16(), message: status.canonical_reason().unwrap_or("").into() });
        }
        if resp.content_length().is_some_and(|l| l as usize > limit) {
            return Err(SummError::Network("resource too large".into()));
        }
        let bytes = resp.bytes().await.map_err(network_error)?;
        if bytes.len() > limit {
            return Err(SummError::Network("resource too large".into()));
        }
        Ok(bytes.to_vec())
    }
}
