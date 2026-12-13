//! Versioned compatibility manifests and framework resolution.
//!
//! Three manifests ship with SUMM (see `manifests/` in the repository) and can be
//! replaced by validated remote copies without an application update:
//!
//! * `frameworks.json` describes each framework, its upstream repository, installation
//!   rules and pinned release assets (with checksums).
//! * `compatibility.json` records which framework releases are known to support which game
//!   versions, emulators and platforms, with the evidence behind every statement.
//! * `emulators.json` holds per-emulator data used by emulator backends.
//!
//! The resolver never assumes that a newer framework release supports an older (or newer)
//! game version: only explicitly listed combinations are considered supported.

pub mod manifest;
pub mod resolve;
pub mod rules;
mod validate;

pub use manifest::*;
pub use resolve::{ResolveInput, resolve};
pub use rules::rule_matches;
pub use validate::{validate_compatibility, validate_emulators, validate_frameworks};

use summ_core::Result;

pub const BUNDLED_FRAMEWORKS: &str = include_str!("../../../manifests/frameworks.json");
pub const BUNDLED_COMPATIBILITY: &str = include_str!("../../../manifests/compatibility.json");
pub const BUNDLED_EMULATORS: &str = include_str!("../../../manifests/emulators.json");

/// The three manifests, validated together.
#[derive(Clone, Debug)]
pub struct ManifestSet {
    pub frameworks: FrameworksManifest,
    pub compatibility: CompatibilityManifest,
    pub emulators: EmulatorsManifest,
}

impl ManifestSet {
    pub fn bundled() -> Result<Self> {
        Self::parse(BUNDLED_FRAMEWORKS, BUNDLED_COMPATIBILITY, BUNDLED_EMULATORS)
    }

    pub fn parse(frameworks: &str, compatibility: &str, emulators: &str) -> Result<Self> {
        let frameworks: FrameworksManifest = serde_json::from_str(frameworks)
            .map_err(|e| summ_core::SummError::Manifest(format!("frameworks.json: {e}")))?;
        let compatibility: CompatibilityManifest = serde_json::from_str(compatibility)
            .map_err(|e| summ_core::SummError::Manifest(format!("compatibility.json: {e}")))?;
        let emulators: EmulatorsManifest = serde_json::from_str(emulators)
            .map_err(|e| summ_core::SummError::Manifest(format!("emulators.json: {e}")))?;
        validate_frameworks(&frameworks)?;
        validate_compatibility(&compatibility, &frameworks)?;
        validate_emulators(&emulators)?;
        Ok(ManifestSet { frameworks, compatibility, emulators })
    }

    pub fn framework(&self, id: &str) -> Option<&FrameworkDef> {
        self.frameworks.frameworks.iter().find(|f| f.id == id)
    }

    pub fn emulator(&self, id: &str) -> Option<&EmulatorDef> {
        self.emulators.emulators.iter().find(|e| e.id == id)
    }

    /// Lowest revision of the three; used to reject downgrades.
    pub fn revision(&self) -> u64 {
        self.frameworks.revision.min(self.compatibility.revision).min(self.emulators.revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_manifests_validate() {
        let set = ManifestSet::bundled().expect("bundled manifests must validate");
        assert!(set.framework("arcropolis").is_some());
        assert!(set.emulator("eden").is_some());
    }
}
