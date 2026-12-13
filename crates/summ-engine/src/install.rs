//! Install plans for downloads and local archives/folders.

use std::path::Path;

use summ_archives::{Limits, StagedTree};
use summ_core::model::{EngineEvent, InstallPlanView, InstalledModView, LayoutEntry, ModOrigin, RelationKind, RequirementTarget};
use summ_core::{Result, StoragePath, SummError};
use summ_database::RelationRecord;
use summ_installer::{InstallPlan, InstallRequest, execute_install, library, plan_install};

use crate::Engine;

pub(crate) struct PendingPlan {
    plan: InstallPlan,
    staged: StagedTree,
    files: Vec<(StoragePath, u64)>,
    request: InstallRequest,
    gb_requirements: Vec<summ_core::model::GbRequirement>,
}

impl Drop for PendingPlan {
    fn drop(&mut self) {
        self.staged.cleanup();
    }
}

fn file_stem(name: &str) -> String {
    let n = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    n.trim_end_matches(".tar").to_string()
}

impl Engine {
    fn stage(&self, archive: &Path, task: &str) -> Result<StagedTree> {
        let dir = self.paths.staging_dir.join(uuid::Uuid::new_v4().simple().to_string());
        let mut cb = |done: u64, total: u64| {
            self.progress(task, "Extracting", done, total, "");
            true
        };
        let r = summ_archives::extract(archive, &dir, &Limits::default(), Some(&mut cb));
        // Close the progress shown for extraction. A failure is reported through the result,
        // so the event carries no message.
        self.emit(EngineEvent::TaskFinished { task_id: task.to_string(), ok: r.is_ok(), message: String::new() });
        r
    }

    fn make_plan(&self, staged: StagedTree, request: InstallRequest, gb_requirements: Vec<summ_core::model::GbRequirement>) -> Result<InstallPlanView> {
        let files: Vec<(StoragePath, u64)> = staged.files.iter().map(|e| (e.path.clone(), e.size)).collect();
        let mut warnings = Vec::new();
        if !staged.listing.rejected.is_empty() {
            warnings.push(format!(
                "{} unsafe archive entr(ies) were skipped (e.g. {}: {}).",
                staged.listing.rejected.len(),
                staged.listing.rejected[0].raw_name,
                staged.listing.rejected[0].reason
            ));
        }
        if !staged.listing.nested_archives.is_empty() {
            warnings.push(format!(
                "The archive contains other archives ({}). They are not extracted; if they hold the actual mod, extract them and import the folder.",
                staged.listing.nested_archives.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")
            ));
        }
        let mut plan = self.with_ctx(|ctx| plan_install(ctx, &files, request.clone()))?;
        plan.view.warnings.splice(0..0, warnings);
        let view = plan.view.clone();
        self.plans.lock().insert(view.plan_id.clone(), PendingPlan { plan, staged, files, request, gb_requirements });
        Ok(view)
    }

    /// Plans installing a completed download. A GameBanana download of an installed mod
    /// becomes an update of that mod.
    pub fn plan_download(&self, download_id: &str) -> Result<InstallPlanView> {
        let d = self.downloads.get(download_id).ok_or_else(|| SummError::NotFound(format!("download {download_id}")))?;
        if d.state != summ_core::model::DownloadState::Completed {
            return Err(SummError::InvalidInput("the download has not finished".into()));
        }
        if d.gb_mod_id.is_none() {
            return Err(SummError::InvalidInput(format!("{} is a framework release; install it from Frameworks", d.label)));
        }
        let path = d.local_path.clone().ok_or_else(|| SummError::NotFound("downloaded file".into()))?;
        let mut req = InstallRequest::local(&file_stem(&d.file_name));
        req.source_name = Some(d.file_name.clone());
        req.skip_bundled_loaders = self.settings().skip_bundled_loaders;
        let mut gb_requirements = Vec::new();
        if let (Some(mod_id), Some(file_id)) = (d.gb_mod_id, d.gb_file_id) {
            req.origin = ModOrigin::GameBanana;
            req.gb_mod_id = Some(mod_id);
            req.gb_file_id = Some(file_id);
            req.name = d.label.clone();
            if let Ok(details) = self.gb_mod(mod_id) {
                let file = details.files.iter().chain(details.archived_files.iter()).find(|f| f.id == file_id);
                req.gb_file_md5 = file.and_then(|f| f.md5.clone());
                req.version = file.and_then(|f| f.version.clone()).or(details.summary.version.clone());
                req.gb_date_updated = Some(details.summary.date_updated);
                req.name = details.summary.name.clone();
                gb_requirements = details.requirements.clone();
            }
            let emu = self.active()?.install.id;
            if let Some(existing) = self.db.find_mod_by_gb(&emu, mod_id)?.into_iter().find(|m| m.gb_file_id == Some(file_id) || m.gb_mod_id == Some(mod_id)) {
                if !existing.enabled {
                    self.set_mod_enabled(&existing.id, true)?;
                }
                req.existing_mod_id = Some(existing.id);
            }
        }
        let task = format!("plan-{download_id}");
        let staged = self.stage(Path::new(&path), &task)?;
        self.make_plan(staged, req, gb_requirements)
    }

    /// Plans installing a local archive or an extracted folder.
    pub fn plan_local(&self, path: &str, name: Option<String>) -> Result<InstallPlanView> {
        let p = Path::new(path);
        let display = name.unwrap_or_else(|| file_stem(&p.file_name().and_then(|n| n.to_str()).unwrap_or("Mod").to_string()));
        let mut req = InstallRequest::local(&display);
        req.source_name = p.file_name().and_then(|n| n.to_str()).map(str::to_string);
        req.skip_bundled_loaders = self.settings().skip_bundled_loaders;
        let staged = self.stage(p, "plan-local")?;
        self.make_plan(staged, req, vec![])
    }

    /// Re-plans with layout editor changes (target and folder per group).
    pub fn relayout(&self, plan_id: &str, layout: Vec<LayoutEntry>, name: Option<String>) -> Result<InstallPlanView> {
        let mut plans = self.plans.lock();
        let pending = plans.get_mut(plan_id).ok_or_else(|| SummError::NotFound("install plan (it may have expired)".into()))?;
        let mut req = pending.request.clone();
        req.layout_overrides = Some(layout);
        if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
            req.name = n.trim().to_string();
        }
        let plan = self.with_ctx(|ctx| plan_install(ctx, &pending.files, req.clone()))?;
        let view = plan.view.clone();
        pending.plan = plan;
        pending.request = req;
        Ok(view)
    }

    pub fn discard_plan(&self, plan_id: &str) {
        self.plans.lock().remove(plan_id);
    }

    /// Installs a plan. `confirmed` is required when the plan replaces files that are not
    /// part of the mod.
    pub fn execute_plan(&self, plan_id: &str, confirmed: bool) -> Result<(InstalledModView, Vec<String>)> {
        let pending = self.plans.lock().remove(plan_id).ok_or_else(|| SummError::NotFound("install plan (it may have expired)".into()))?;
        let task = format!("install-{plan_id}");
        let label = format!("Installing {}", pending.request.name);
        let outcome = {
            let mut cb = |done: u64, total: u64| {
                self.progress(&task, &label, done, total, "");
                true
            };
            self.with_ctx_mut(|ctx| execute_install(ctx, &pending.plan, &pending.staged, confirmed, Some(&mut cb)))
        };
        let outcome = match outcome {
            Ok(o) => o,
            Err(e) => {
                self.emit(EngineEvent::TaskFinished { task_id: task, ok: false, message: e.to_string() });
                if matches!(e, SummError::Conflict(_)) {
                    // Keep the plan so the user can confirm and retry.
                    self.plans.lock().insert(plan_id.to_string(), pending);
                }
                return Err(e);
            }
        };
        // GameBanana requirements become library relations.
        let rels: Vec<RelationRecord> = pending
            .gb_requirements
            .iter()
            .map(|r| RelationRecord {
                id: 0,
                mod_id: outcome.mod_id.clone(),
                kind: RelationKind::Requires,
                target_name: r.name.clone(),
                target_url: r.url.clone(),
                target_mod_id: None,
                target_framework: match &r.target {
                    RequirementTarget::Framework { framework_id } => Some(framework_id.clone()),
                    _ => None,
                },
                source: "gamebanana".into(),
                detail: None,
            })
            .collect();
        self.db.replace_relations_from_source(&outcome.mod_id, "gamebanana", &rels)?;
        self.emit(EngineEvent::TaskFinished { task_id: task, ok: true, message: format!("Installed {}", pending.request.name) });
        self.emit(EngineEvent::LibraryChanged);
        let view = self.with_ctx(|ctx| library::get_mod(ctx, &outcome.mod_id))?;
        Ok((view, outcome.warnings))
    }
}
