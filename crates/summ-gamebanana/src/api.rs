//! Raw apiv11 response shapes (only the fields SUMM uses; everything is optional because the
//! API omits empty fields).

use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
pub struct Metadata {
    #[serde(rename = "_nRecordCount", default)]
    pub record_count: u64,
    #[serde(rename = "_nPerpage", default)]
    pub per_page: u32,
    #[serde(rename = "_bIsComplete", default)]
    pub is_complete: bool,
}

#[derive(Debug, Deserialize)]
pub struct Paged<T> {
    #[serde(rename = "_aMetadata", default)]
    pub metadata: Metadata,
    #[serde(rename = "_aRecords", default = "Vec::new")]
    pub records: Vec<T>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Image {
    #[serde(rename = "_sBaseUrl", default)]
    pub base_url: String,
    #[serde(rename = "_sFile", default)]
    pub file: String,
    #[serde(rename = "_sFile220")]
    pub file220: Option<String>,
    #[serde(rename = "_sFile530")]
    pub file530: Option<String>,
    #[serde(rename = "_sFile800")]
    pub file800: Option<String>,
    #[serde(rename = "_sCaption")]
    pub caption: Option<String>,
}

impl Image {
    pub fn url(&self, variant: Option<&String>) -> Option<String> {
        if self.base_url.is_empty() {
            return None;
        }
        let f = variant.unwrap_or(&self.file);
        if f.is_empty() { None } else { Some(format!("{}/{}", self.base_url, f)) }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PreviewMedia {
    #[serde(rename = "_aImages", default)]
    pub images: Vec<Image>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Member {
    #[serde(rename = "_idRow", default)]
    pub id: u64,
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_sProfileUrl")]
    pub profile_url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CategoryRef {
    #[serde(rename = "_idRow")]
    pub id: Option<u64>,
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_sProfileUrl")]
    pub profile_url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct GameRef {
    #[serde(rename = "_idRow", default)]
    pub id: u64,
}

/// A submission in list endpoints (Subfeed, Mod/Index, Util/Search/Results).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Record {
    #[serde(rename = "_idRow", default)]
    pub id: u64,
    #[serde(rename = "_sModelName", default)]
    pub model_name: String,
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_sProfileUrl", default)]
    pub profile_url: String,
    #[serde(rename = "_tsDateAdded", default)]
    pub date_added: i64,
    #[serde(rename = "_tsDateModified", default)]
    pub date_modified: i64,
    #[serde(rename = "_tsDateUpdated")]
    pub date_updated: Option<i64>,
    #[serde(rename = "_bHasFiles", default)]
    pub has_files: bool,
    #[serde(rename = "_aTags", default)]
    pub tags: serde_json::Value,
    #[serde(rename = "_aPreviewMedia", default)]
    pub preview: PreviewMedia,
    #[serde(rename = "_aSubmitter", default)]
    pub submitter: Member,
    #[serde(rename = "_aGame")]
    pub game: Option<GameRef>,
    #[serde(rename = "_aRootCategory")]
    pub root_category: Option<CategoryRef>,
    #[serde(rename = "_aSubCategory")]
    pub sub_category: Option<CategoryRef>,
    #[serde(rename = "_sVersion")]
    pub version: Option<String>,
    #[serde(rename = "_bIsObsolete", default)]
    pub is_obsolete: bool,
    #[serde(rename = "_sInitialVisibility")]
    pub initial_visibility: Option<String>,
    #[serde(rename = "_bHasContentRatings", default)]
    pub has_content_ratings: bool,
    #[serde(rename = "_nLikeCount", default)]
    pub likes: u64,
    #[serde(rename = "_nViewCount", default)]
    pub views: u64,
    #[serde(rename = "_nDownloadCount", default)]
    pub downloads: u64,
    #[serde(rename = "_bIsPrivate", default)]
    pub is_private: bool,
}

/// An item of `Game/<id>/TopSubs`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TopSub {
    #[serde(rename = "_idRow", default)]
    pub id: u64,
    #[serde(rename = "_sModelName", default)]
    pub model_name: String,
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_sProfileUrl", default)]
    pub profile_url: String,
    #[serde(rename = "_sImageUrl")]
    pub image_url: Option<String>,
    #[serde(rename = "_sThumbnailUrl")]
    pub thumbnail_url: Option<String>,
    #[serde(rename = "_sInitialVisibility")]
    pub initial_visibility: Option<String>,
    #[serde(rename = "_sPeriod")]
    pub period: Option<String>,
    #[serde(rename = "_aSubmitter", default)]
    pub submitter: Member,
    #[serde(rename = "_nLikeCount", default)]
    pub likes: u64,
    #[serde(rename = "_aRootCategory")]
    pub root_category: Option<CategoryRef>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Category {
    #[serde(rename = "_idRow", default)]
    pub id: u64,
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_nItemCount", default)]
    pub item_count: u64,
    #[serde(rename = "_sIconUrl")]
    pub icon_url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct File {
    #[serde(rename = "_idRow", default)]
    pub id: u64,
    #[serde(rename = "_sFile", default)]
    pub file: String,
    #[serde(rename = "_nFilesize", default)]
    pub size: u64,
    #[serde(rename = "_tsDateAdded", default)]
    pub date_added: i64,
    #[serde(rename = "_nDownloadCount", default)]
    pub download_count: u64,
    #[serde(rename = "_sDownloadUrl", default)]
    pub download_url: String,
    #[serde(rename = "_sMd5Checksum")]
    pub md5: Option<String>,
    #[serde(rename = "_sAnalysisResult")]
    pub analysis_result: Option<String>,
    #[serde(rename = "_sAvResult")]
    pub av_result: Option<String>,
    #[serde(rename = "_bIsArchived", default)]
    pub is_archived: bool,
    #[serde(rename = "_sVersion")]
    pub version: Option<String>,
    #[serde(rename = "_sDescription")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CreditAuthor {
    #[serde(rename = "_sRole")]
    pub role: Option<String>,
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_sProfileUrl")]
    pub profile_url: Option<String>,
    #[serde(rename = "_sUrl")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CreditGroup {
    #[serde(rename = "_sGroupName", default)]
    pub group: String,
    #[serde(rename = "_aAuthors", default)]
    pub authors: Vec<CreditAuthor>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct LicenseChecklist {
    #[serde(default)]
    pub yes: Vec<String>,
    #[serde(default)]
    pub ask: Vec<String>,
    #[serde(default)]
    pub no: Vec<String>,
}

/// `Mod/<id>/ProfilePage`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Profile {
    #[serde(flatten)]
    pub record: Record,
    #[serde(rename = "_bIsTrashed", default)]
    pub is_trashed: bool,
    #[serde(rename = "_bIsWithheld", default)]
    pub is_withheld: bool,
    #[serde(rename = "_nUpdatesCount", default)]
    pub updates_count: u64,
    #[serde(rename = "_aFiles", default)]
    pub files: Vec<File>,
    #[serde(rename = "_aArchivedFiles", default)]
    pub archived_files: Vec<File>,
    #[serde(rename = "_aLicenseChecklist")]
    pub license_checklist: Option<LicenseChecklist>,
    #[serde(rename = "_sDescription")]
    pub description: Option<String>,
    #[serde(rename = "_sText")]
    pub text: Option<String>,
    #[serde(rename = "_aCategory")]
    pub category: Option<CategoryRef>,
    #[serde(rename = "_aCredits", default)]
    pub credits: Vec<CreditGroup>,
    #[serde(rename = "_aRequirements", default)]
    pub requirements: Vec<Vec<String>>,
}

/// `Mod/<id>?_csvProperties=...` (update checks).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Brief {
    #[serde(rename = "_idRow", default)]
    pub id: u64,
    #[serde(rename = "_sName", default)]
    pub name: String,
    #[serde(rename = "_tsDateUpdated")]
    pub date_updated: Option<i64>,
    #[serde(rename = "_tsDateModified")]
    pub date_modified: Option<i64>,
    #[serde(rename = "_sVersion")]
    pub version: Option<String>,
    #[serde(rename = "_bIsObsolete", default)]
    pub is_obsolete: bool,
}
