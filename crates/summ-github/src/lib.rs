//! GitHub releases API client (used to resolve framework assets and their SHA-256 digests).

pub mod http;

use std::sync::Arc;

use regex::Regex;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use serde::Deserialize;
use summ_core::{Result, SummError};

pub use http::{CachedHttp, Fetched, build_client, user_agent};

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct GithubAsset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
    #[serde(default)]
    pub content_type: Option<String>,
    /// `sha256:<hex>` for assets uploaded since GitHub started computing digests.
    #[serde(default)]
    pub digest: Option<String>,
}

impl GithubAsset {
    pub fn sha256(&self) -> Option<String> {
        self.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).map(str::to_ascii_lowercase)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct GithubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    pub html_url: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub assets: Vec<GithubAsset>,
}

pub struct GithubClient {
    http: Arc<CachedHttp>,
    api_base: String,
}

/// Validates `owner/name`.
pub fn validate_repo(repo: &str) -> Result<()> {
    let re = Regex::new(r"^[A-Za-z0-9_.-]{1,100}/[A-Za-z0-9_.-]{1,100}$").expect("static regex");
    if re.is_match(repo) && !repo.contains("..") {
        Ok(())
    } else {
        Err(SummError::InvalidInput(format!("invalid GitHub repository {repo:?}")))
    }
}

impl GithubClient {
    pub fn new(http: Arc<CachedHttp>) -> Self {
        GithubClient { http, api_base: "https://api.github.com".into() }
    }

    fn headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/vnd.github+json"));
        h.insert("X-GitHub-Api-Version", HeaderValue::from_static("2022-11-28"));
        h
    }

    /// Published releases of a repository, newest first (drafts excluded).
    pub async fn releases(&self, repo: &str) -> Result<(Vec<GithubRelease>, bool)> {
        validate_repo(repo)?;
        let url = format!("{}/repos/{repo}/releases?per_page=100", self.api_base);
        let f = self.http.get_text(&url, 3600, Self::headers()).await?;
        let mut list: Vec<GithubRelease> = serde_json::from_str(&f.body).map_err(|e| SummError::Other(format!("unexpected GitHub response: {e}")))?;
        list.retain(|r| !r.draft);
        Ok((list, f.stale))
    }

    pub async fn release_by_tag(&self, repo: &str, tag: &str) -> Result<GithubRelease> {
        let (list, _) = self.releases(repo).await?;
        list.into_iter()
            .find(|r| r.tag_name == tag)
            .ok_or_else(|| SummError::NotFound(format!("release {tag} of {repo}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_release_json_and_digest() {
        let json = r#"[{"tag_name":"v4.1.4","name":"4.1.4","html_url":"https://github.com/Raytwo/ARCropolis/releases/tag/v4.1.4",
            "published_at":"2025-01-01T00:00:00Z","prerelease":false,"draft":false,
            "assets":[{"name":"release.zip","size":10,"browser_download_url":"https://github.com/x","digest":"sha256:ABCDEF"}]}]"#;
        let list: Vec<GithubRelease> = serde_json::from_str(json).unwrap();
        assert_eq!(list[0].assets[0].sha256().as_deref(), Some("abcdef"));
        assert!(validate_repo("Raytwo/ARCropolis").is_ok());
        assert!(validate_repo("../etc").is_err());
        assert!(validate_repo("a/b/c").is_err());
    }
}
