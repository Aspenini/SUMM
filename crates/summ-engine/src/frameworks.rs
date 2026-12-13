//! Framework resolution, download, verification and installation.

use summ_compatibility::{ResolveInput, resolve};
use summ_core::model::{EngineEvent, FrameworkCandidate, FrameworkSelection, FrameworkStatus, ResolvedSetup, SetupMode};
use summ_core::{Result, SummError};
use summ_downloads::DownloadRequest;
use summ_frameworks as fw;

use crate::Engine;

/// Hosts framework assets are downloaded from (GitHub redirects release assets to its CDN).
const GITHUB_HOSTS: &[&str] = &["github.com"];

impl Engine {
    pub fn framework_status(&self) -> Result<Vec<FrameworkStatus>> {
        let m = self.manifests();
        self.with_ctx(|ctx| fw::status(ctx, &m))
    }

    /// Chooses framework releases for the active emulator and game version.
    pub fn resolve_setup(&self, mode: SetupMode, selections: Vec<FrameworkSelection>, extra: Vec<String>) -> Result<ResolvedSetup> {
        let a = self.active()?;
        let game = self.require_game_version()?;
        let installed = fw::installed_ids(&self.framework_status()?);
        let m = self.manifests();
        let input = ResolveInput {
            game_version: game,
            emulator_id: &a.install.backend_id,
            emulator_version: a.install.version.as_deref(),
            os: self.os,
            mode,
            selections: &selections,
            extra_frameworks: &extra,
            installed: &installed,
            allow_experimental: self.settings().allow_experimental,
        };
        Ok(resolve(&m, &input))
    }

    /// Downloads, verifies and installs the given releases in order. `replace_manual`
    /// allows replacing manually installed copies (they are kept in `.summ/replaced`).
    pub fn install_frameworks(&self, candidates: Vec<FrameworkCandidate>, replace_manual: bool) -> Result<Vec<String>> {
        let task = uuid::Uuid::new_v4().simple().to_string();
        let mut messages = Vec::new();
        let total = candidates.len() as u64;
        let result = (|| -> Result<()> {
            for (i, c) in candidates.iter().enumerate() {
                self.progress(&task, "Installing frameworks", i as u64, total, &format!("Downloading {} {}", c.name, c.version));
                let path = self.fetch_framework_asset(c)?;
                self.progress(&task, "Installing frameworks", i as u64, total, &format!("Installing {} {}", c.name, c.version));
                let m = self.manifests();
                let staging = self.paths.staging_dir.join(format!("fw-{}", uuid::Uuid::new_v4().simple()));
                let outcome = self.with_ctx_mut(|ctx| {
                    let plan = fw::plan_install(ctx, &m, &c.framework_id, &c.version, &path, &staging)?;
                    let r = fw::execute_install(ctx, &plan, replace_manual);
                    plan.cleanup();
                    r.map(|_| plan.warnings.clone())
                });
                let _ = std::fs::remove_dir_all(&staging);
                messages.extend(outcome?);
                messages.push(format!("Installed {} {}", c.name, c.version));
                self.emit(EngineEvent::FrameworksChanged);
            }
            Ok(())
        })();
        let ok = result.is_ok();
        self.emit(EngineEvent::TaskFinished {
            task_id: task,
            ok,
            message: match &result {
                Ok(()) => messages.last().cloned().unwrap_or_default(),
                Err(e) => e.to_string(),
            },
        });
        result.map(|_| messages)
    }

    /// Downloads a pinned framework asset, cross-checking GitHub's published digest.
    fn fetch_framework_asset(&self, c: &FrameworkCandidate) -> Result<std::path::PathBuf> {
        let m = self.manifests();
        let def = m.framework(&c.framework_id).ok_or_else(|| SummError::NotFound(c.framework_id.clone()))?;
        let pin = def.pin(&c.version).ok_or_else(|| SummError::Unsupported(format!("{} {} is not in the manifest", def.name, c.version)))?;
        let sha = pin.sha256.clone().ok_or_else(|| SummError::Integrity(format!("{} {} has no pinned checksum", def.name, c.version)))?;
        // GitHub publishes SHA-256 digests for release assets; if it disagrees with the
        // manifest, the release was changed after it was reviewed.
        match self.rt.block_on(self.github.release_by_tag(&def.repository, &pin.tag)) {
            Ok(rel) => {
                if let Some(asset) = rel.assets.iter().find(|a| a.name == pin.asset) {
                    if let Some(gh) = asset.sha256() {
                        if !gh.eq_ignore_ascii_case(&sha) {
                            return Err(SummError::Integrity(format!(
                                "{} {}: GitHub's checksum differs from the reviewed manifest; refusing to install",
                                def.name, pin.tag
                            )));
                        }
                    }
                } else {
                    return Err(SummError::NotFound(format!("{} is no longer attached to {} {}", pin.asset, def.name, pin.tag)));
                }
            }
            Err(e) => tracing::info!("GitHub cross-check skipped ({e}); relying on the manifest checksum"),
        }
        // Reuse a completed, verified download of the same asset.
        let url = def.download_url(&pin.tag, &pin.asset);
        for d in self.downloads.list() {
            if d.url == url && d.state == summ_core::model::DownloadState::Completed {
                if let Some(p) = d.local_path.as_ref().map(std::path::PathBuf::from) {
                    if p.exists() && fw::sha256_file(&p).map(|h| h.eq_ignore_ascii_case(&sha)).unwrap_or(false) {
                        return Ok(p);
                    }
                }
            }
        }
        let view = self.downloads.enqueue(DownloadRequest {
            label: format!("{} {}", def.name, pin.tag),
            url,
            file_name: pin.asset.clone(),
            expected_size: Some(pin.size),
            md5: None,
            sha256: Some(sha),
            gb_mod_id: None,
            gb_file_id: None,
            allowed_hosts: GITHUB_HOSTS.iter().map(|s| s.to_string()).collect(),
        })?;
        let done = self.rt.block_on(self.downloads.wait(&view.id))?;
        match done.state {
            summ_core::model::DownloadState::Completed => done.local_path.map(Into::into).ok_or_else(|| SummError::Other("download has no file".into())),
            _ => Err(SummError::Network(done.error.unwrap_or_else(|| "download did not complete".into()))),
        }
    }

    pub fn uninstall_framework(&self, framework_id: &str) -> Result<Vec<String>> {
        let m = self.manifests();
        let mut warnings = Vec::new();
        for def in &m.frameworks.frameworks {
            if def.requires.iter().any(|g| g.any_of.iter().any(|r| r == framework_id)) {
                if self.db.list_frameworks(&self.active()?.install.id)?.iter().any(|r| r.framework_id == def.id) {
                    warnings.push(format!("{} needs a plugin loader; it will not load until one is installed again.", def.name));
                }
            }
        }
        self.with_ctx_mut(|ctx| fw::uninstall(ctx, framework_id))?;
        self.emit(EngineEvent::FrameworksChanged);
        Ok(warnings)
    }

    /// Reinstalls the recorded version of a managed framework.
    pub fn repair_framework(&self, framework_id: &str) -> Result<Vec<String>> {
        let a = self.active()?;
        let rec = self
            .db
            .list_frameworks(&a.install.id)?
            .into_iter()
            .find(|r| r.framework_id == framework_id)
            .ok_or_else(|| SummError::NotFound(format!("{framework_id} is not managed by SUMM")))?;
        let setup = self.resolve_setup(SetupMode::Advanced, vec![FrameworkSelection { framework_id: framework_id.into(), version: rec.version.clone() }], vec![])?;
        let c = setup
            .selections
            .into_iter()
            .chain(setup.alternatives)
            .find(|c| c.framework_id == framework_id && c.version == rec.version)
            .ok_or_else(|| SummError::NotFound(format!("{framework_id} {} is no longer in the manifest", rec.version)))?;
        self.install_frameworks(vec![c], false)
    }
}
