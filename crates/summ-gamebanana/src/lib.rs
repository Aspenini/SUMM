//! Native GameBanana client for Super Smash Bros. Ultimate (game 6498), using the public
//! apiv11 endpoints the GameBanana website itself uses.
//!
//! Respecting GameBanana rules:
//! * content marked `warn`/`hide` by GameBanana is filtered according to the user's mature
//!   content setting (hidden by default);
//! * private, withheld and trashed submissions are never offered for download;
//! * files flagged by GameBanana's antivirus scan are refused;
//! * requirements, credits and license permissions are shown as published by the author.

pub mod api;
pub mod html;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use sha2::{Digest, Sha256};
use summ_core::model::{
    ContentVisibility, GbCategory, GbCredit, GbFeed, GbFile, GbModDetails, GbModSummary, GbPage, GbRequirement, MatureFilter, RequirementTarget,
};
use summ_core::{GAMEBANANA_GAME_ID, Result, SummError, now_unix};
use summ_github::CachedHttp;

const API: &str = "https://gamebanana.com/apiv11";
const TTL_FEED: i64 = 600;
const TTL_PROFILE: i64 = 1800;
const TTL_STATIC: i64 = 86_400;

/// A framework the requirement matcher can recognize.
#[derive(Clone, Debug)]
pub struct FrameworkHint {
    pub id: String,
    pub name: String,
    pub repository: String,
}

/// Sort orders for category browsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexSort {
    Newest,
    Updated,
    MostDownloaded,
    MostLiked,
    MostViewed,
    MostCommented,
}

impl IndexSort {
    fn param(self) -> &'static str {
        match self {
            IndexSort::Newest => "Generic_Newest",
            IndexSort::Updated => "Generic_LatestUpdated",
            IndexSort::MostDownloaded => "Generic_MostDownloaded",
            IndexSort::MostLiked => "Generic_MostLiked",
            IndexSort::MostViewed => "Generic_MostViewed",
            IndexSort::MostCommented => "Generic_MostCommented",
        }
    }
}

/// Result of a lightweight update check.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateInfo {
    pub mod_id: u64,
    pub name: String,
    pub version: Option<String>,
    pub date_updated: i64,
    pub is_obsolete: bool,
}

pub struct GameBananaClient {
    http: Arc<CachedHttp>,
    thumbnails_dir: PathBuf,
    frameworks: Vec<FrameworkHint>,
}

fn visibility(v: Option<&str>) -> ContentVisibility {
    match v {
        Some("warn") => ContentVisibility::Warn,
        Some("hide") => ContentVisibility::Hide,
        _ => ContentVisibility::Show,
    }
}

/// Whether a submission passes the user's mature content filter.
pub fn passes_filter(v: ContentVisibility, filter: MatureFilter) -> bool {
    match filter {
        MatureFilter::Hide => v == ContentVisibility::Show,
        MatureFilter::Blur | MatureFilter::Show => true,
    }
}

fn tags(v: &serde_json::Value) -> Vec<String> {
    match v {
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|t| match t {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Object(o) => o.get("_sValue").or_else(|| o.get("_sTitle")).and_then(|x| x.as_str()).map(str::to_string),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

fn summary(r: &api::Record) -> GbModSummary {
    let img = r.preview.images.first();
    GbModSummary {
        id: r.id,
        name: r.name.clone(),
        profile_url: if r.profile_url.is_empty() { format!("https://gamebanana.com/mods/{}", r.id) } else { r.profile_url.clone() },
        submitter: r.submitter.name.clone(),
        submitter_url: r.submitter.profile_url.clone(),
        thumbnail_url: img.and_then(|i| i.url(i.file220.as_ref().or(i.file530.as_ref()))),
        image_url: img.and_then(|i| i.url(i.file800.as_ref().or(i.file530.as_ref()))),
        root_category: r.root_category.as_ref().map(|c| c.name.clone()),
        sub_category: r.sub_category.as_ref().map(|c| c.name.clone()),
        version: r.version.clone().filter(|v| !v.is_empty()),
        likes: r.likes,
        views: r.views,
        downloads: r.downloads,
        date_added: r.date_added,
        date_updated: r.date_updated.unwrap_or(r.date_modified.max(r.date_added)),
        has_files: r.has_files,
        visibility: visibility(r.initial_visibility.as_deref()),
        is_obsolete: r.is_obsolete,
        tags: tags(&r.tags),
        period: None,
    }
}

fn top_summary(t: &api::TopSub) -> GbModSummary {
    GbModSummary {
        id: t.id,
        name: t.name.clone(),
        profile_url: t.profile_url.clone(),
        submitter: t.submitter.name.clone(),
        submitter_url: t.submitter.profile_url.clone(),
        thumbnail_url: t.thumbnail_url.clone(),
        image_url: t.image_url.clone(),
        root_category: t.root_category.as_ref().map(|c| c.name.clone()),
        sub_category: None,
        version: None,
        likes: t.likes,
        views: 0,
        downloads: 0,
        date_added: 0,
        date_updated: 0,
        has_files: true,
        visibility: visibility(t.initial_visibility.as_deref()),
        is_obsolete: false,
        tags: vec![],
        period: t.period.clone(),
    }
}

fn file(f: &api::File) -> GbFile {
    GbFile {
        id: f.id,
        file_name: f.file.clone(),
        size: f.size,
        md5: f.md5.clone().filter(|m| m.len() == 32),
        download_url: f.download_url.clone(),
        version: f.version.clone().filter(|v| !v.is_empty()),
        description: f.description.clone().filter(|d| !d.is_empty()),
        date_added: f.date_added,
        download_count: f.download_count,
        antivirus_result: f.av_result.clone(),
        analysis_result: f.analysis_result.clone(),
        is_archived: f.is_archived,
    }
}

/// Classifies a requirement as a GameBanana mod, a SUMM-managed framework or an external link.
pub fn requirement_target(name: &str, url: Option<&str>, frameworks: &[FrameworkHint]) -> RequirementTarget {
    if let Some(u) = url {
        let lu = u.to_ascii_lowercase();
        for f in frameworks {
            if lu.contains(&format!("github.com/{}", f.repository.to_ascii_lowercase())) {
                return RequirementTarget::Framework { framework_id: f.id.clone() };
            }
        }
        if let Some(rest) = lu.split("gamebanana.com/mods/").nth(1) {
            if let Ok(id) = rest.split(['/', '?', '#']).next().unwrap_or("").parse::<u64>() {
                return RequirementTarget::GameBananaMod { mod_id: id };
            }
        }
    }
    let ln = name.to_ascii_lowercase();
    for f in frameworks {
        if ln.split(|c: char| !c.is_alphanumeric()).any(|w| w == f.name.to_ascii_lowercase()) {
            return RequirementTarget::Framework { framework_id: f.id.clone() };
        }
    }
    RequirementTarget::External
}

/// GameBanana hosts that thumbnails may be downloaded from.
fn allowed_image_host(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .filter(|u| u.scheme() == "https")
        .and_then(|u| u.host_str().map(str::to_string))
        .is_some_and(|h| h == "gamebanana.com" || h.ends_with(".gamebanana.com"))
}

impl GameBananaClient {
    pub fn new(http: Arc<CachedHttp>, thumbnails_dir: PathBuf, frameworks: Vec<FrameworkHint>) -> Self {
        GameBananaClient { http, thumbnails_dir, frameworks }
    }

    fn headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));
        h
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, url: &str, ttl: i64) -> Result<T> {
        let f = self.http.get_text(url, ttl, Self::headers()).await?;
        serde_json::from_str(&f.body).map_err(|e| SummError::Other(format!("unexpected GameBanana response from {url}: {e}")))
    }

    fn page(p: api::Paged<api::Record>, page: u32, filter: MatureFilter) -> GbPage {
        let per_page = p.metadata.per_page;
        let items = p
            .records
            .iter()
            .filter(|r| r.model_name.is_empty() || r.model_name == "Mod")
            .filter(|r| !r.is_private)
            .map(summary)
            .filter(|s| passes_filter(s.visibility, filter))
            .collect();
        GbPage { items, page, per_page, total: p.metadata.record_count, is_complete: p.metadata.is_complete }
    }

    /// One of the Discover feeds.
    pub async fn feed(&self, feed: GbFeed, page: u32, filter: MatureFilter) -> Result<GbPage> {
        let page = page.max(1);
        let g = GAMEBANANA_GAME_ID;
        match feed {
            GbFeed::Featured | GbFeed::Trending => {
                if page > 1 {
                    return Ok(GbPage { items: vec![], page, per_page: 0, total: 0, is_complete: true });
                }
                let list: Vec<api::TopSub> = self.get(&format!("{API}/Game/{g}/TopSubs"), TTL_FEED).await?;
                let items: Vec<GbModSummary> = list
                    .iter()
                    .filter(|t| t.model_name == "Mod")
                    .filter(|t| feed == GbFeed::Featured || matches!(t.period.as_deref(), Some("today" | "week")))
                    .map(top_summary)
                    .filter(|s| passes_filter(s.visibility, filter))
                    .collect();
                let n = items.len() as u64;
                Ok(GbPage { items, page, per_page: n as u32, total: n, is_complete: true })
            }
            GbFeed::Latest | GbFeed::Updated => {
                let sort = if feed == GbFeed::Latest { "new" } else { "updated" };
                let url = format!("{API}/Game/{g}/Subfeed?_nPage={page}&_sSort={sort}&_csvModelInclusions=Mod");
                Ok(Self::page(self.get(&url, TTL_FEED).await?, page, filter))
            }
            GbFeed::Popular => self.index(None, IndexSort::MostDownloaded, page, filter).await,
            GbFeed::MostLiked => self.index(None, IndexSort::MostLiked, page, filter).await,
            GbFeed::MostViewed => self.index(None, IndexSort::MostViewed, page, filter).await,
        }
    }

    /// Mods of the game, optionally within a category.
    pub async fn index(&self, category: Option<u64>, sort: IndexSort, page: u32, filter: MatureFilter) -> Result<GbPage> {
        let page = page.max(1);
        let mut url = format!(
            "{API}/Mod/Index?_nPerpage=20&_nPage={page}&_aFilters%5BGeneric_Game%5D={}&_sSort={}",
            GAMEBANANA_GAME_ID,
            sort.param()
        );
        if let Some(c) = category {
            url.push_str(&format!("&_aFilters%5BGeneric_Category%5D={c}"));
        }
        Ok(Self::page(self.get(&url, TTL_FEED).await?, page, filter))
    }

    pub async fn search(&self, query: &str, page: u32, filter: MatureFilter) -> Result<GbPage> {
        let q = query.trim();
        if q.len() < 2 {
            return Err(SummError::InvalidInput("enter at least two characters to search".into()));
        }
        let page = page.max(1);
        let mut u = url::Url::parse(&format!("{API}/Util/Search/Results")).expect("static url");
        u.query_pairs_mut()
            .append_pair("_sModelName", "Mod")
            .append_pair("_sOrder", "best_match")
            .append_pair("_idGameRow", &GAMEBANANA_GAME_ID.to_string())
            .append_pair("_sSearchString", q)
            .append_pair("_nPage", &page.to_string());
        Ok(Self::page(self.get(u.as_str(), TTL_FEED).await?, page, filter))
    }

    pub async fn categories(&self) -> Result<Vec<GbCategory>> {
        let url = format!("{API}/Mod/Categories?_idGameRow={GAMEBANANA_GAME_ID}&_sSort=a_to_z&_bShowEmpty=true");
        let list: Vec<api::Category> = self.get(&url, TTL_STATIC).await?;
        Ok(list.into_iter().map(|c| GbCategory { id: c.id, name: c.name, item_count: c.item_count, icon_url: c.icon_url }).collect())
    }

    /// Full submission page. Fails for submissions of other games.
    pub async fn mod_details(&self, id: u64) -> Result<GbModDetails> {
        let p: api::Profile = self.get(&format!("{API}/Mod/{id}/ProfilePage"), TTL_PROFILE).await?;
        if let Some(g) = &p.record.game {
            if g.id != GAMEBANANA_GAME_ID {
                return Err(SummError::Unsupported("this GameBanana submission is not a Super Smash Bros. Ultimate mod".into()));
            }
        }
        let mut s = summary(&p.record);
        if s.sub_category.is_none() {
            s.sub_category = p.category.as_ref().map(|c| c.name.clone());
        }
        let screenshots = p.record.preview.images.iter().filter_map(|i| i.url(i.file800.as_ref().or(i.file530.as_ref()))).collect();
        let credits = p
            .credits
            .iter()
            .flat_map(|g| {
                g.authors.iter().map(move |a| GbCredit {
                    group: g.group.clone(),
                    name: a.name.clone(),
                    role: a.role.clone().filter(|r| !r.is_empty()),
                    profile_url: a.profile_url.clone().or(a.url.clone()).and_then(|u| html::safe_url(&u)),
                })
            })
            .collect();
        let requirements = p
            .requirements
            .iter()
            .filter_map(|r| {
                let name = r.first()?.trim().to_string();
                let url = r.get(1).and_then(|u| html::safe_url(u));
                Some(GbRequirement { target: requirement_target(&name, url.as_deref(), &self.frameworks), name, url })
            })
            .collect();
        let mut license = Vec::new();
        if let Some(l) = &p.license_checklist {
            license.extend(l.yes.iter().map(|x| format!("Allowed: {x}")));
            license.extend(l.ask.iter().map(|x| format!("Ask the author: {x}")));
            license.extend(l.no.iter().map(|x| format!("Not allowed: {x}")));
        }
        let blocked = p.is_withheld || p.is_trashed || p.record.is_private;
        Ok(GbModDetails {
            summary: s,
            description: p.text.as_deref().map(html::to_blocks).unwrap_or_default(),
            short_description: p.description.clone().filter(|d| !d.is_empty()),
            files: if blocked { vec![] } else { p.files.iter().map(file).collect() },
            archived_files: if blocked { vec![] } else { p.archived_files.iter().map(file).collect() },
            credits,
            requirements,
            screenshots,
            license_summary: license,
            category_id: p.category.as_ref().and_then(|c| c.id),
            updates_count: p.updates_count,
            is_withheld: p.is_withheld,
            is_trashed: p.is_trashed,
            fetched_at: now_unix(),
        })
    }

    /// The file list GameBanana extracted from an uploaded archive (lets the user review an
    /// archive before downloading it).
    pub async fn file_listing(&self, file_id: u64) -> Result<Vec<String>> {
        let f = self.http.get_text(&format!("{API}/File/{file_id}/RawFileList"), TTL_STATIC, HeaderMap::new()).await?;
        Ok(f.body.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
    }

    /// Lightweight metadata for update checks. Always revalidated (`ttl` = 0 still uses ETags).
    pub async fn update_info(&self, id: u64) -> Result<UpdateInfo> {
        let url = format!("{API}/Mod/{id}?_csvProperties=_idRow,_sName,_tsDateUpdated,_tsDateModified,_sVersion,_bIsObsolete");
        let b: api::Brief = self.get(&url, 0).await?;
        Ok(UpdateInfo {
            mod_id: b.id,
            name: b.name,
            version: b.version.filter(|v| !v.is_empty()),
            date_updated: b.date_updated.or(b.date_modified).unwrap_or(0),
            is_obsolete: b.is_obsolete,
        })
    }

    /// Ensures a file may be downloaded under GameBanana's rules.
    pub fn check_downloadable(details: &GbModDetails, file_id: u64) -> Result<GbFile> {
        if details.is_withheld || details.is_trashed {
            return Err(SummError::Unsupported("this submission is withheld or trashed on GameBanana and cannot be downloaded".into()));
        }
        let f = details
            .files
            .iter()
            .chain(details.archived_files.iter())
            .find(|f| f.id == file_id)
            .ok_or_else(|| SummError::NotFound(format!("file {file_id} of this submission")))?;
        if let Some(av) = f.antivirus_result.as_deref() {
            if !av.eq_ignore_ascii_case("clean") && !av.is_empty() {
                return Err(SummError::Unsupported(format!("GameBanana's antivirus scan flagged this file ({av}); SUMM will not download it")));
            }
        }
        let host_ok = url::Url::parse(&f.download_url)
            .ok()
            .filter(|u| u.scheme() == "https")
            .and_then(|u| u.host_str().map(str::to_string))
            .is_some_and(|h| h == "gamebanana.com" || h.ends_with(".gamebanana.com"));
        if !host_ok {
            return Err(SummError::Unsupported("unexpected download location".into()));
        }
        Ok(f.clone())
    }

    /// Downloads (once) and returns the local path of a GameBanana image.
    pub async fn thumbnail(&self, url: &str) -> Result<PathBuf> {
        if !allowed_image_host(url) {
            return Err(SummError::InvalidInput("images are only loaded from GameBanana".into()));
        }
        let ext = Path::new(url.split('?').next().unwrap_or(url))
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif"))
            .unwrap_or("img")
            .to_ascii_lowercase();
        let name = format!("{}.{ext}", hex::encode(&Sha256::digest(url.as_bytes())[..16]));
        let path = self.thumbnails_dir.join(name);
        if tokio::fs::metadata(&path).await.is_ok() {
            return Ok(path);
        }
        let bytes = self.http.get_bytes(url, 12 * 1024 * 1024).await?;
        tokio::fs::create_dir_all(&self.thumbnails_dir).await?;
        let tmp = path.with_extension("part");
        tokio::fs::write(&tmp, &bytes).await?;
        tokio::fs::rename(&tmp, &path).await?;
        Ok(path)
    }

    /// Removes cached thumbnails older than `max_age` seconds.
    pub fn prune_thumbnails(&self, max_age: i64) -> Result<usize> {
        let mut removed = 0;
        let Ok(rd) = std::fs::read_dir(&self.thumbnails_dir) else { return Ok(0) };
        let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(max_age.max(0) as u64);
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                if m.is_file() && m.modified().map(|t| t < cutoff).unwrap_or(false) && std::fs::remove_file(e.path()).is_ok() {
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn research(name: &str) -> Option<String> {
        let dir = std::env::var("SUMM_RESEARCH_DIR").ok()?;
        std::fs::read_to_string(Path::new(&dir).join(name)).ok()
    }

    #[test]
    fn parses_sample_records() {
        let json = r#"{"_aMetadata":{"_nRecordCount":2,"_nPerpage":15,"_bIsComplete":true},"_aRecords":[
            {"_idRow":1,"_sModelName":"Mod","_sName":"A","_sProfileUrl":"https://gamebanana.com/mods/1","_tsDateAdded":5,"_tsDateModified":6,
             "_bHasFiles":true,"_aTags":["x"],"_aPreviewMedia":{"_aImages":[{"_sBaseUrl":"https://images.gamebanana.com/img/ss/mods","_sFile":"a.jpg","_sFile220":"220-90_a.jpg"}]},
             "_aSubmitter":{"_idRow":2,"_sName":"Me"},"_sInitialVisibility":"show","_nLikeCount":3},
            {"_idRow":2,"_sModelName":"Mod","_sName":"B","_sInitialVisibility":"warn"}]}"#;
        let p: api::Paged<api::Record> = serde_json::from_str(json).unwrap();
        let page = GameBananaClient::page(p, 1, MatureFilter::Hide);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].thumbnail_url.as_deref(), Some("https://images.gamebanana.com/img/ss/mods/220-90_a.jpg"));
        let p: api::Paged<api::Record> = serde_json::from_str(json).unwrap();
        assert_eq!(GameBananaClient::page(p, 1, MatureFilter::Blur).items.len(), 2);

        // Real responses captured during development, when available.
        for f in ["subfeed.json", "modindex.json", "search.json"] {
            if let Some(body) = research(f) {
                let p: api::Paged<api::Record> = serde_json::from_str(&body).unwrap();
                assert!(!p.records.is_empty(), "{f}");
            }
        }
        if let Some(body) = research("profile.json") {
            let p: api::Profile = serde_json::from_str(&body).unwrap();
            assert!(!p.files.is_empty());
        }
    }

    #[test]
    fn requirement_targets() {
        let fw = vec![
            FrameworkHint { id: "arcropolis".into(), name: "ARCropolis".into(), repository: "Raytwo/ARCropolis".into() },
            FrameworkHint { id: "smashline".into(), name: "Smashline".into(), repository: "HDR-Development/smashline".into() },
        ];
        assert_eq!(
            requirement_target("ARCropolis (Latest Version)", Some("https://github.com/Raytwo/ARCropolis/releases/latest"), &fw),
            RequirementTarget::Framework { framework_id: "arcropolis".into() }
        );
        assert_eq!(requirement_target("Dep", Some("https://gamebanana.com/mods/12345"), &fw), RequirementTarget::GameBananaMod { mod_id: 12345 });
        assert_eq!(requirement_target("smashline plugin", None, &fw), RequirementTarget::Framework { framework_id: "smashline".into() });
        assert_eq!(requirement_target("Something", Some("https://example.com"), &fw), RequirementTarget::External);
        assert!(allowed_image_host("https://images.gamebanana.com/a.jpg"));
        assert!(!allowed_image_host("https://evil.example/a.jpg"));
        assert!(!allowed_image_host("http://images.gamebanana.com/a.jpg"));
    }
}
