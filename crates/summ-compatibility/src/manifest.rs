use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use summ_core::OsKind;
use summ_core::model::{FrameworkKind, SupportStatus};

// ----------------------------------------------------------------------------- frameworks

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameworksManifest {
    pub schema_version: u32,
    pub revision: u64,
    pub frameworks: Vec<FrameworkDef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetFormat {
    /// A ZIP archive installed through `install_rules`.
    Zip,
    /// A single file installed through `install_rules` (matched by asset name).
    File,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstallRule {
    /// Path pattern inside the asset; `**/` matches any leading directories.
    #[serde(rename = "match")]
    pub pattern: String,
    /// SDMC-relative destination.
    pub dest: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RequirementGroup {
    /// Satisfied when any listed framework is installed.
    pub any_of: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssetPin {
    pub tag: String,
    pub asset: String,
    pub size: u64,
    pub sha256: Option<String>,
    /// Where `sha256` came from when GitHub published no digest for the asset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256_source: Option<String>,
    pub published: String,
    pub release_url: String,
    #[serde(default)]
    pub prerelease: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameworkDef {
    pub id: String,
    pub name: String,
    pub kind: FrameworkKind,
    /// GitHub `owner/name`.
    pub repository: String,
    pub homepage: String,
    pub description: String,
    pub asset_pattern: String,
    pub format: AssetFormat,
    pub install_rules: Vec<InstallRule>,
    pub detect_files: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub requires: Vec<RequirementGroup>,
    pub assets: Vec<AssetPin>,
}

impl FrameworkDef {
    pub fn pin(&self, tag: &str) -> Option<&AssetPin> {
        self.assets.iter().find(|a| a.tag == tag)
    }

    pub fn download_url(&self, tag: &str, asset: &str) -> String {
        format!("https://github.com/{}/releases/download/{}/{}", self.repository, tag, asset)
    }
}

// -------------------------------------------------------------------------- compatibility

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameInfo {
    pub title_id: String,
    pub gamebanana_id: u64,
    pub known_versions: Vec<String>,
    pub latest: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmulatorCompat {
    pub id: String,
    pub status: SupportStatus,
    pub platforms: Vec<OsKind>,
    #[serde(default)]
    pub min_version: Option<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompatEntry {
    pub id: String,
    pub framework: String,
    /// Exact release tags this entry covers.
    pub versions: Vec<String>,
    pub game_versions: Vec<String>,
    pub status: SupportStatus,
    #[serde(default)]
    pub requires: Vec<RequirementGroup>,
    #[serde(default)]
    pub emulators: Vec<EmulatorCompat>,
    pub platforms: Vec<OsKind>,
    #[serde(default)]
    pub known_issues: Vec<String>,
    pub evidence: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecommendedComponent {
    pub framework: String,
    pub version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recommendation {
    pub game_version: String,
    pub emulator: String,
    pub components: Vec<RecommendedComponent>,
    #[serde(default)]
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompatibilityManifest {
    pub schema_version: u32,
    pub revision: u64,
    pub generated: String,
    pub game: GameInfo,
    pub entries: Vec<CompatEntry>,
    pub recommendations: Vec<Recommendation>,
}

// ------------------------------------------------------------------------------ emulators

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DesktopDef {
    pub data_dir_name: String,
    pub portable_dir_name: String,
    pub executables: BTreeMap<String, Vec<String>>,
    pub config_file: String,
    pub log_file: String,
    pub game_list_cache: String,
    #[serde(default)]
    pub legacy_data_dirs: Vec<String>,
    #[serde(default)]
    pub source_refs: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AndroidPackage {
    pub package: String,
    pub variant: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AndroidDef {
    pub packages: Vec<AndroidPackage>,
    pub documents_provider_suffix: String,
    pub documents_root_id: String,
    pub sdmc_subpath: String,
    #[serde(default)]
    pub source_refs: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModPathsDef {
    pub sdmc_contents: String,
    pub arc_mods: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmulatorDef {
    pub id: String,
    pub name: String,
    pub homepage: String,
    pub source: String,
    pub docs: String,
    pub desktop: Option<DesktopDef>,
    pub android: Option<AndroidDef>,
    pub mod_paths: ModPathsDef,
    #[serde(default)]
    pub setup_instructions: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub limitations: BTreeMap<String, Vec<String>>,
}

impl EmulatorDef {
    pub fn instructions_for(&self, os: OsKind) -> Vec<String> {
        self.setup_instructions.get(os.as_str()).cloned().unwrap_or_default()
    }

    pub fn limitations_for(&self, os: OsKind) -> Vec<String> {
        let mut out = self.limitations.get(os.as_str()).cloned().unwrap_or_default();
        out.extend(self.limitations.get("all").cloned().unwrap_or_default());
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmulatorsManifest {
    pub schema_version: u32,
    pub revision: u64,
    pub emulators: Vec<EmulatorDef>,
}
