//! Bundled and remotely updated manifests. A remote set is only used when it validates and
//! its revision is higher than what is in use, so updates can never downgrade the data.

use std::sync::Arc;

use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use summ_compatibility::ManifestSet;
use summ_core::{Result, SummError};
use summ_database::Database;
use summ_emulators::EmulatorRegistry;

use crate::Engine;

const REMOTE_KEY: &str = "manifest:remote";

#[derive(Serialize, Deserialize)]
struct StoredSet {
    frameworks: String,
    compatibility: String,
    emulators: String,
    url: String,
}

/// Loads the newest valid manifest set: bundled, or a previously downloaded one.
pub(crate) fn load(db: &Database) -> Result<(ManifestSet, String)> {
    let bundled = ManifestSet::bundled()?;
    if let Some(stored) = db.get_json::<StoredSet>(REMOTE_KEY)? {
        match ManifestSet::parse(&stored.frameworks, &stored.compatibility, &stored.emulators) {
            Ok(set) if set.revision() > bundled.revision() => return Ok((set, format!("remote ({})", stored.url))),
            Ok(_) => {}
            Err(e) => tracing::warn!("ignoring stored manifests: {e}"),
        }
    }
    Ok((bundled, "bundled".into()))
}

impl Engine {
    pub fn manifest_revision(&self) -> u64 {
        self.manifests().revision()
    }

    pub fn manifest_source(&self) -> String {
        self.manifest_source.read().clone()
    }

    /// Fetches manifests from the configured URL (`<base>/frameworks.json`,
    /// `compatibility.json`, `emulators.json`). Returns the revision in use afterwards.
    pub fn refresh_manifests(&self) -> Result<u64> {
        let Some(base) = self.settings().remote_manifest_url.filter(|u| !u.trim().is_empty()) else {
            return Err(SummError::InvalidInput("no manifest update URL is configured (Settings → Manifest updates)".into()));
        };
        if !base.starts_with("https://") {
            return Err(SummError::InvalidInput("the manifest URL must use HTTPS".into()));
        }
        let base = base.trim_end_matches('/').to_string();
        let http = self.http.clone();
        let fetch = |name: &'static str| {
            let http = http.clone();
            let url = format!("{base}/{name}");
            async move { http.get_text(&url, 0, HeaderMap::new()).await.map(|f| (f.body, f.stale)) }
        };
        let (fw, compat, emu) = self.rt.block_on(async { tokio::try_join!(fetch("frameworks.json"), fetch("compatibility.json"), fetch("emulators.json")) })?;
        if fw.1 || compat.1 || emu.1 {
            return Err(SummError::Network("the manifest server could not be reached".into()));
        }
        let set = ManifestSet::parse(&fw.0, &compat.0, &emu.0)?;
        let current = self.manifest_revision();
        if set.revision() <= current {
            return Ok(current);
        }
        self.db.set_json(REMOTE_KEY, &StoredSet { frameworks: fw.0, compatibility: compat.0, emulators: emu.0, url: base.clone() })?;
        *self.registry.write() = EmulatorRegistry::with_builtin(&set);
        let rev = set.revision();
        *self.manifests.write() = Arc::new(set);
        *self.manifest_source.write() = format!("remote ({base})");
        self.emit(summ_core::model::EngineEvent::FrameworksChanged);
        Ok(rev)
    }
}
