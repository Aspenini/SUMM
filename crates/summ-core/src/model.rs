//! Frontend-facing data model shared by the desktop and Android applications.
//!
//! These types are deliberately plain (strings, integers, vectors, simple enums) so they
//! translate directly into Kotlin through UniFFI when the `uniffi` feature is enabled.

use serde::{Deserialize, Serialize};

use crate::OsKind;

macro_rules! model_enum {
    ($(#[$m:meta])* pub enum $name:ident { $($body:tt)* }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
        $(#[$m])*
        pub enum $name { $($body)* }
    };
}

macro_rules! model_data_enum {
    ($(#[$m:meta])* pub enum $name:ident { $($body:tt)* }) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
        $(#[$m])*
        pub enum $name { $($body)* }
    };
}

macro_rules! model_record {
    ($(#[$m:meta])* pub struct $name:ident { $($body:tt)* }) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
        $(#[$m])*
        pub struct $name { $($body)* }
    };
}

// ---------------------------------------------------------------------------------------
// Compatibility
// ---------------------------------------------------------------------------------------

model_enum! {
    /// Confidence level of a compatibility statement.
    pub enum SupportStatus {
        /// Tested end-to-end (framework observed running in the emulator).
        Verified,
        /// Documented by upstream release notes/documentation or reported by users.
        ReportedWorking,
        /// Expected to work but not documented for this configuration.
        Experimental,
        /// Known not to work.
        Incompatible,
        /// No information.
        Unknown,
    }
}

impl SupportStatus {
    pub fn rank(&self) -> u8 {
        match self {
            SupportStatus::Verified => 4,
            SupportStatus::ReportedWorking => 3,
            SupportStatus::Experimental => 2,
            SupportStatus::Unknown => 1,
            SupportStatus::Incompatible => 0,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            SupportStatus::Verified => "Verified",
            SupportStatus::ReportedWorking => "Reported working",
            SupportStatus::Experimental => "Experimental",
            SupportStatus::Incompatible => "Incompatible",
            SupportStatus::Unknown => "Unknown",
        }
    }
}

// ---------------------------------------------------------------------------------------
// Emulators
// ---------------------------------------------------------------------------------------

model_data_enum! {
    /// Where an emulator's virtual SD card can be reached.
    pub enum StorageLocation {
        Unset,
        /// A native filesystem directory (desktop, or Android shared storage paths).
        LocalPath { path: String },
        /// A Storage Access Framework tree grant (Android). `sdmc_subpath` is the SD card
        /// directory relative to the granted tree root (for Eden's provider: `sdmc`).
        AndroidTree { tree_uri: String, sdmc_subpath: String },
    }
}

model_record! {
    pub struct EmulatorInstall {
        /// Stable identifier for this installation.
        pub id: String,
        /// Backend that understands this emulator, e.g. `eden`.
        pub backend_id: String,
        pub display_name: String,
        /// Build variant (Android flavor, portable, nightly...).
        pub variant: Option<String>,
        pub version: Option<String>,
        pub executable: Option<String>,
        pub data_dir: Option<String>,
        pub sdmc: StorageLocation,
        pub portable: bool,
        /// How the installation was found (auto-detected path, user selection...).
        pub detection_source: String,
        pub android_package: Option<String>,
    }
}

model_record! {
    pub struct GameVersionDetection {
        pub version: Option<String>,
        /// Where the version came from, e.g. `eden_game_list_cache`, `user`.
        pub source: String,
        pub detail: String,
    }
}

model_record! {
    pub struct EmulatorBackendInfo {
        pub id: String,
        pub display_name: String,
        pub homepage: String,
        pub supported_os: Vec<OsKind>,
        pub android_packages: Vec<String>,
        pub setup_instructions: Vec<String>,
        pub limitations: Vec<String>,
    }
}

// ---------------------------------------------------------------------------------------
// Frameworks
// ---------------------------------------------------------------------------------------

model_enum! {
    pub enum FrameworkKind {
        /// Provides the ExeFS code loader (Skyline, Ozone). Mutually exclusive.
        Loader,
        /// A Skyline/Ozone plugin (ARCropolis, Smashline).
        Plugin,
        /// Any other dependency required by mods.
        Dependency,
    }
}

model_enum! {
    pub enum InstalledState {
        NotInstalled,
        /// Installed by SUMM; SUMM owns the files.
        Managed,
        /// Present but installed outside SUMM; SUMM never claims these files.
        Unmanaged,
        /// Some expected files are missing.
        Partial,
        /// Installed by SUMM but files were changed afterwards.
        Modified,
    }
}

model_record! {
    pub struct FrameworkStatus {
        pub framework_id: String,
        pub name: String,
        pub kind: FrameworkKind,
        pub state: InstalledState,
        pub installed_version: Option<String>,
        pub files: Vec<String>,
        pub missing_files: Vec<String>,
        pub notes: Vec<String>,
    }
}

model_record! {
    pub struct FrameworkCandidate {
        pub framework_id: String,
        pub name: String,
        pub kind: FrameworkKind,
        pub version: String,
        pub status: SupportStatus,
        pub recommended: bool,
        pub notes: Vec<String>,
        /// Links to release notes or documentation backing `status`.
        pub evidence: Vec<String>,
        pub asset_name: String,
        pub asset_url: String,
        pub sha256: Option<String>,
        pub size: u64,
        pub release_url: String,
    }
}

model_record! {
    pub struct ResolvedSetup {
        pub game_version: String,
        pub emulator_backend: String,
        pub emulator_version: Option<String>,
        pub os: OsKind,
        /// Components selected for installation.
        pub selections: Vec<FrameworkCandidate>,
        /// Other versions the user may pick in advanced mode.
        pub alternatives: Vec<FrameworkCandidate>,
        pub warnings: Vec<String>,
        /// Issues that prevent a working installation (e.g. unsupported game version).
        pub blocking_issues: Vec<String>,
        pub manifest_revision: u64,
    }
}

model_enum! {
    pub enum SetupMode {
        Automatic,
        Advanced,
    }
}

model_record! {
    /// Explicit framework choice made in advanced mode.
    pub struct FrameworkSelection {
        pub framework_id: String,
        pub version: String,
    }
}

// ---------------------------------------------------------------------------------------
// Installation plans
// ---------------------------------------------------------------------------------------

model_enum! {
    pub enum PlanAction {
        Create,
        Replace,
        Remove,
        Skip,
        Stash,
        Restore,
    }
}

model_enum! {
    pub enum OwnerKind {
        Nobody,
        Mod,
        Framework,
        /// Present on disk but not recorded by SUMM (manual installation).
        Unmanaged,
    }
}

model_record! {
    pub struct PlannedFile {
        /// SDMC-relative destination.
        pub dest: String,
        pub action: PlanAction,
        pub size: u64,
        pub current_owner: OwnerKind,
        pub current_owner_name: Option<String>,
        pub reason: Option<String>,
    }
}

model_enum! {
    pub enum LayoutTarget {
        /// `ultimate/mods/<folder>/...`
        ArcMod,
        /// `atmosphere/contents/01006A800016E000/romfs/skyline/plugins/...`
        SkylinePlugin,
        /// `atmosphere/contents/01006A800016E000/exefs/...`
        ExeFs,
        /// `atmosphere/contents/01006A800016E000/romfs/...` (non-plugin romfs content)
        RomFs,
        /// Copied relative to the SD card root as-is.
        SdmcRoot,
        Ignore,
    }
}

model_record! {
    /// How one top-level item of an archive is mapped onto the SD card. Editable by the user
    /// in the manual layout editor.
    pub struct LayoutEntry {
        pub source: String,
        pub target: LayoutTarget,
        /// For `ArcMod`: the folder name under `ultimate/mods`. Otherwise informational.
        pub destination: String,
        pub file_count: u64,
        pub bytes: u64,
        pub confident: bool,
        pub note: Option<String>,
    }
}

model_record! {
    pub struct InstallPlanView {
        pub plan_id: String,
        pub title: String,
        pub files: Vec<PlannedFile>,
        pub layout: Vec<LayoutEntry>,
        pub warnings: Vec<String>,
        pub conflicts: Vec<ConflictView>,
        /// Destructive changes exist (replacing files SUMM does not own, etc.).
        pub requires_confirmation: bool,
        /// The archive could not be classified reliably; the layout should be reviewed.
        pub needs_layout_review: bool,
        pub total_bytes: u64,
        pub create_count: u64,
        pub replace_count: u64,
        pub remove_count: u64,
    }
}

// ---------------------------------------------------------------------------------------
// GameBanana
// ---------------------------------------------------------------------------------------

model_enum! {
    pub enum ContentVisibility {
        Show,
        /// GameBanana asks for a content warning before showing this submission.
        Warn,
        /// GameBanana hides this submission by default.
        Hide,
    }
}

model_enum! {
    pub enum MatureFilter {
        /// Remove submissions that GameBanana marks for warning or hiding.
        Hide,
        /// Show them with blurred media and a notice.
        Blur,
        Show,
    }
}

model_enum! {
    pub enum GbFeed {
        /// GameBanana "top submissions" (curated by period).
        Featured,
        /// Top submissions of the current day and week.
        Trending,
        Latest,
        Updated,
        Popular,
        MostLiked,
        MostViewed,
    }
}

model_record! {
    pub struct GbModSummary {
        pub id: u64,
        pub name: String,
        pub profile_url: String,
        pub submitter: String,
        pub submitter_url: Option<String>,
        pub thumbnail_url: Option<String>,
        pub image_url: Option<String>,
        pub root_category: Option<String>,
        pub sub_category: Option<String>,
        pub version: Option<String>,
        pub likes: u64,
        pub views: u64,
        pub downloads: u64,
        pub date_added: i64,
        pub date_updated: i64,
        pub has_files: bool,
        pub visibility: ContentVisibility,
        pub is_obsolete: bool,
        pub tags: Vec<String>,
        pub period: Option<String>,
    }
}

model_record! {
    pub struct GbPage {
        pub items: Vec<GbModSummary>,
        pub page: u32,
        pub per_page: u32,
        pub total: u64,
        pub is_complete: bool,
    }
}

model_record! {
    pub struct GbCategory {
        pub id: u64,
        pub name: String,
        pub item_count: u64,
        pub icon_url: Option<String>,
    }
}

model_record! {
    pub struct GbFile {
        pub id: u64,
        pub file_name: String,
        pub size: u64,
        pub md5: Option<String>,
        pub download_url: String,
        pub version: Option<String>,
        pub description: Option<String>,
        pub date_added: i64,
        pub download_count: u64,
        pub antivirus_result: Option<String>,
        pub analysis_result: Option<String>,
        pub is_archived: bool,
    }
}

model_record! {
    pub struct GbCredit {
        pub group: String,
        pub name: String,
        pub role: Option<String>,
        pub profile_url: Option<String>,
    }
}

model_data_enum! {
    pub enum RequirementTarget {
        /// Another GameBanana submission.
        GameBananaMod { mod_id: u64 },
        /// A framework SUMM manages (ARCropolis, Smashline, ...).
        Framework { framework_id: String },
        /// Anything else; shown as a link.
        External,
    }
}

model_record! {
    pub struct GbRequirement {
        pub name: String,
        pub url: Option<String>,
        pub target: RequirementTarget,
    }
}

model_record! {
    pub struct RichSpan {
        pub text: String,
        pub bold: bool,
        pub italic: bool,
        pub underline: bool,
        pub strike: bool,
        pub code: bool,
        /// Only `http`/`https` links survive sanitization.
        pub link: Option<String>,
    }
}

model_data_enum! {
    /// Sanitized, natively renderable description content.
    pub enum RichBlock {
        Heading { level: u8, spans: Vec<RichSpan> },
        Paragraph { spans: Vec<RichSpan> },
        ListItem { ordered: bool, index: u32, depth: u8, spans: Vec<RichSpan> },
        Quote { spans: Vec<RichSpan> },
        Code { text: String },
        Image { url: String, alt: Option<String> },
        Rule,
    }
}

model_record! {
    pub struct GbModDetails {
        pub summary: GbModSummary,
        pub description: Vec<RichBlock>,
        pub short_description: Option<String>,
        pub files: Vec<GbFile>,
        pub archived_files: Vec<GbFile>,
        pub credits: Vec<GbCredit>,
        pub requirements: Vec<GbRequirement>,
        pub screenshots: Vec<String>,
        pub license_summary: Vec<String>,
        pub category_id: Option<u64>,
        pub updates_count: u64,
        pub is_withheld: bool,
        pub is_trashed: bool,
        pub fetched_at: i64,
    }
}

// ---------------------------------------------------------------------------------------
// Downloads
// ---------------------------------------------------------------------------------------

model_enum! {
    pub enum DownloadState {
        Queued,
        Running,
        Paused,
        Verifying,
        Completed,
        Failed,
        Cancelled,
    }
}

impl DownloadState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, DownloadState::Completed | DownloadState::Failed | DownloadState::Cancelled)
    }
}

model_record! {
    pub struct DownloadView {
        pub id: String,
        pub label: String,
        pub url: String,
        pub file_name: String,
        pub state: DownloadState,
        pub bytes_done: u64,
        pub bytes_total: Option<u64>,
        pub speed_bps: u64,
        pub eta_seconds: Option<u64>,
        pub error: Option<String>,
        pub created_at: i64,
        pub finished_at: Option<i64>,
        pub gb_mod_id: Option<u64>,
        pub gb_file_id: Option<u64>,
        pub local_path: Option<String>,
        pub resumable: bool,
        pub attempts: u32,
    }
}

// ---------------------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------------------

model_enum! {
    pub enum ModKind {
        ArcMod,
        Plugin,
        Modpack,
        ExeFsPatch,
        Mixed,
        Unknown,
    }
}

model_enum! {
    pub enum ModOrigin {
        GameBanana,
        LocalArchive,
        /// Existing files adopted into the library ("import manually installed mod").
        Adopted,
    }
}

model_record! {
    pub struct InstalledModView {
        pub id: String,
        pub name: String,
        pub kind: ModKind,
        pub origin: ModOrigin,
        pub version: Option<String>,
        pub enabled: bool,
        pub installed_at: i64,
        pub updated_at: i64,
        pub file_count: u64,
        pub total_bytes: u64,
        pub gb_mod_id: Option<u64>,
        pub gb_file_id: Option<u64>,
        pub gb_profile_url: Option<String>,
        pub update_available: bool,
        pub latest_version: Option<String>,
        pub arc_folders: Vec<String>,
        pub issues: Vec<String>,
        pub notes: Option<String>,
        pub priority: i32,
    }
}

model_enum! {
    pub enum FileState {
        Ok,
        Missing,
        Modified,
        /// Moved aside because the mod is disabled.
        Stashed,
    }
}

model_record! {
    pub struct ModFileView {
        pub path: String,
        pub size: u64,
        pub state: FileState,
        pub sha256: String,
    }
}

model_enum! {
    pub enum RelationKind {
        Requires,
        ConflictsWith,
    }
}

model_record! {
    pub struct ModRelationView {
        pub id: i64,
        pub kind: RelationKind,
        pub target_name: String,
        pub target_url: Option<String>,
        pub target_mod_id: Option<String>,
        pub target_framework: Option<String>,
        pub satisfied: bool,
        /// `gamebanana` (from submission metadata) or `manual` (user defined).
        pub source: String,
        pub detail: Option<String>,
    }
}

model_enum! {
    pub enum ConflictKind {
        /// Two mods write the same SD card file.
        SameFile,
        /// Two ARCropolis mods replace the same game asset.
        ArcAsset,
        /// Two plugins with the same file name, or two loaders.
        Plugin,
        /// A conflict declared by the user or the compatibility manifest.
        Declared,
        /// Requirement or version mismatch with installed frameworks.
        Framework,
        /// A file SUMM does not manage would be overwritten.
        Unmanaged,
    }
}

model_enum! {
    pub enum Severity {
        Info,
        Warning,
        Error,
    }
}

model_record! {
    pub struct ConflictView {
        pub kind: ConflictKind,
        pub severity: Severity,
        pub subject: String,
        pub mods: Vec<String>,
        pub explanation: String,
    }
}

// ---------------------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------------------

model_record! {
    pub struct ProfileFramework {
        pub framework_id: String,
        pub version_requirement: String,
    }
}

model_record! {
    pub struct ProfileView {
        pub id: String,
        pub name: String,
        pub description: Option<String>,
        pub mod_ids: Vec<String>,
        pub frameworks: Vec<ProfileFramework>,
        pub plugin_config: Option<String>,
        /// When set, profile activation also switches the ARCropolis workspace.
        pub arc_workspace: Option<String>,
        pub active: bool,
        pub created_at: i64,
        pub updated_at: i64,
    }
}

model_record! {
    pub struct ProfileApplyReport {
        pub enabled: Vec<String>,
        pub disabled: Vec<String>,
        pub workspace_updated: Option<String>,
        pub warnings: Vec<String>,
    }
}

model_record! {
    pub struct ProfileImportResult {
        pub profile: ProfileView,
        /// Mods referenced by the imported manifest that are not installed; each can be
        /// downloaded from its GameBanana source.
        pub missing: Vec<ProfileMissingMod>,
    }
}

model_record! {
    pub struct ProfileMissingMod {
        pub name: String,
        pub gb_mod_id: Option<u64>,
        pub gb_file_id: Option<u64>,
        pub md5: Option<String>,
    }
}

// ---------------------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------------------

model_enum! {
    pub enum DiagLevel {
        Ok,
        Info,
        Warning,
        Error,
    }
}

model_record! {
    pub struct DiagItem {
        pub category: String,
        pub title: String,
        pub level: DiagLevel,
        pub detail: String,
    }
}

model_record! {
    pub struct DiagnosticsReport {
        pub generated_at: i64,
        pub items: Vec<DiagItem>,
        /// Reminder that file validation is not proof of runtime success.
        pub runtime_note: String,
    }
}

// ---------------------------------------------------------------------------------------
// Settings and setup
// ---------------------------------------------------------------------------------------

model_enum! {
    pub enum ThemeMode {
        System,
        Light,
        Dark,
        /// Pure black backgrounds for OLED displays.
        Oled,
    }
}

model_record! {
    pub struct AppSettings {
        pub theme: ThemeMode,
        pub max_concurrent_downloads: u32,
        pub mature_filter: MatureFilter,
        pub remote_manifest_url: Option<String>,
        pub check_mod_updates: bool,
        pub keep_completed_downloads_days: u32,
        pub allow_experimental: bool,
        pub skip_bundled_loaders: bool,
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            theme: ThemeMode::System,
            max_concurrent_downloads: 3,
            mature_filter: MatureFilter::Hide,
            remote_manifest_url: None,
            check_mod_updates: true,
            keep_completed_downloads_days: 7,
            allow_experimental: false,
            skip_bundled_loaders: true,
        }
    }
}

model_record! {
    pub struct SetupState {
        pub completed: bool,
        pub emulator: Option<EmulatorInstall>,
        pub game_version: Option<String>,
        pub game_version_source: Option<String>,
        pub storage_ok: bool,
        pub storage_message: Option<String>,
    }
}

// ---------------------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------------------

model_data_enum! {
    pub enum EngineEvent {
        DownloadChanged { download: DownloadView },
        TaskProgress { task_id: String, label: String, done: u64, total: u64, message: String },
        TaskFinished { task_id: String, ok: bool, message: String },
        LibraryChanged,
        FrameworksChanged,
        ProfilesChanged,
        Log { level: String, message: String },
    }
}
