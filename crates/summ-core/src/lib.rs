//! Shared primitives for Smash Ultimate Mod Manager (SUMM).
//!
//! Everything a frontend displays is expressed with the types in [`model`]; both the Slint
//! desktop frontend and the Android frontend (through UniFFI) consume these exact types.

pub mod error;
pub mod hash40;
pub mod model;
pub mod path;
pub mod platform;
pub mod version;

pub use error::{Result, SummError};
pub use path::StoragePath;
pub use platform::OsKind;
pub use version::{FrameworkVersion, GameVersion};

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!("summ_core");

/// Super Smash Bros. Ultimate program (title) ID.
pub const SMASH_TITLE_ID: u64 = 0x0100_6A80_0016_E000;
/// Upper-case hexadecimal title ID, as Eden formats it (`{:016X}`) when resolving
/// `sdmc/atmosphere/contents/<title id>`.
pub const SMASH_TITLE_ID_HEX: &str = "01006A800016E000";
/// GameBanana game ID for Super Smash Bros. Ultimate.
pub const GAMEBANANA_GAME_ID: u64 = 6498;

/// SDMC-relative directory holding Smash's LayeredFS content.
pub const SMASH_CONTENTS_DIR: &str = "atmosphere/contents/01006A800016E000";
/// SDMC-relative directory Skyline/Ozone load plugins from.
pub const PLUGINS_DIR: &str = "atmosphere/contents/01006A800016E000/romfs/skyline/plugins";
/// SDMC-relative ExeFS overlay directory (Skyline/Ozone `subsdk9` + `main.npdm`).
pub const EXEFS_DIR: &str = "atmosphere/contents/01006A800016E000/exefs";
/// SDMC-relative directory ARCropolis discovers mods in.
pub const ARC_MODS_DIR: &str = "ultimate/mods";
/// SDMC-relative ARCropolis configuration root.
pub const ARC_CONFIG_DIR: &str = "ultimate/arcropolis/config";
/// SDMC-relative directory SUMM keeps transaction backups in.
pub const SUMM_BACKUP_DIR: &str = ".summ/backups";
/// SDMC-relative directory SUMM moves files of disabled mods into.
pub const SUMM_STASH_DIR: &str = ".summ/disabled";

/// Seconds since the Unix epoch.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
