//! Library operations and update checks.

use summ_core::model::{ConflictKind, ConflictView, DownloadView, EngineEvent, InstalledModView, ModFileView, ModRelationView, RelationKind, Severity};
use summ_core::{Result, SummError};
use summ_database::RelationRecord;
use summ_installer::{UnmanagedItem, library};

use crate::Engine;
use crate::install::{release_stem, update_target_key};

impl Engine {
    pub fn mods(&self) -> Result<Vec<InstalledModView>> {
        self.with_ctx(library::list_mods)
    }

    pub fn mod_info(&self, id: &str) -> Result<InstalledModView> {
        self.with_ctx(|ctx| library::get_mod(ctx, id))
    }

    pub fn mod_files(&self, id: &str, deep: bool) -> Result<Vec<ModFileView>> {
        self.with_ctx(|ctx| library::mod_files(ctx, id, deep))
    }

    pub fn set_mod_enabled(&self, id: &str, enabled: bool) -> Result<Vec<String>> {
        let r = self.with_ctx_mut(|ctx| library::set_enabled(ctx, id, enabled))?;
        self.emit(EngineEvent::LibraryChanged);
        Ok(r)
    }

    pub fn uninstall_mod(&self, id: &str) -> Result<Vec<String>> {
        let r = self.with_ctx_mut(|ctx| library::uninstall(ctx, id))?;
        self.emit(EngineEvent::LibraryChanged);
        self.emit(EngineEvent::ProfilesChanged);
        Ok(r)
    }

    pub fn set_mod_notes(&self, id: &str, notes: Option<String>) -> Result<()> {
        let mut m = self.db.get_mod(id)?.ok_or_else(|| SummError::NotFound(format!("mod {id}")))?;
        m.notes = notes.filter(|n| !n.trim().is_empty());
        self.db.upsert_mod(&m)?;
        self.emit(EngineEvent::LibraryChanged);
        Ok(())
    }

    pub fn rename_mod(&self, id: &str, name: &str) -> Result<()> {
        let mut m = self.db.get_mod(id)?.ok_or_else(|| SummError::NotFound(format!("mod {id}")))?;
        let n = name.trim();
        if n.is_empty() {
            return Err(SummError::InvalidInput("the name cannot be empty".into()));
        }
        m.name = n.to_string();
        self.db.upsert_mod(&m)?;
        self.emit(EngineEvent::LibraryChanged);
        Ok(())
    }

    /// Conflicts between enabled mods, plus framework requirements that are not met.
    pub fn conflicts(&self) -> Result<Vec<ConflictView>> {
        let mut out = self.with_ctx(library::conflicts)?;
        let installed = summ_frameworks::installed_ids(&self.framework_status()?);
        let emu = self.active()?.install.id;
        for m in self.db.list_mods(&emu)?.into_iter().filter(|m| m.enabled) {
            for r in self.db.relations_of(&m.id)? {
                if r.kind == RelationKind::Requires {
                    if let Some(f) = &r.target_framework {
                        if !installed.contains(f) {
                            out.push(ConflictView {
                                kind: ConflictKind::Framework,
                                severity: Severity::Error,
                                subject: format!("{} requires {}", m.name, r.target_name),
                                mods: vec![m.name.clone()],
                                explanation: format!("Install {f} from the Frameworks page."),
                            });
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn relations(&self, mod_id: &str) -> Result<Vec<ModRelationView>> {
        let emu = self.active()?.install.id;
        let mods = self.db.list_mods(&emu)?;
        let installed = summ_frameworks::installed_ids(&self.framework_status()?);
        Ok(self
            .db
            .relations_of(mod_id)?
            .into_iter()
            .map(|r| {
                let satisfied = match r.kind {
                    RelationKind::Requires => {
                        if let Some(f) = &r.target_framework {
                            installed.contains(f)
                        } else if let Some(t) = &r.target_mod_id {
                            mods.iter().any(|m| &m.id == t && m.enabled)
                        } else if let Some(gb) = r.target_url.as_deref().and_then(library::gb_id_from_url) {
                            mods.iter().any(|m| m.gb_mod_id == Some(gb) && m.enabled)
                        } else {
                            false
                        }
                    }
                    RelationKind::ConflictsWith => !r.target_mod_id.as_ref().is_some_and(|t| mods.iter().any(|m| &m.id == t && m.enabled)),
                };
                ModRelationView {
                    id: r.id,
                    kind: r.kind,
                    target_name: r.target_name,
                    target_url: r.target_url,
                    target_mod_id: r.target_mod_id,
                    target_framework: r.target_framework,
                    satisfied,
                    source: r.source,
                    detail: r.detail,
                }
            })
            .collect())
    }

    /// Adds a user-defined dependency or conflict between two installed mods.
    pub fn add_relation(&self, mod_id: &str, kind: RelationKind, target_mod_id: &str, detail: Option<String>) -> Result<i64> {
        let target = self.db.get_mod(target_mod_id)?.ok_or_else(|| SummError::NotFound(format!("mod {target_mod_id}")))?;
        if mod_id == target_mod_id {
            return Err(SummError::InvalidInput("a mod cannot relate to itself".into()));
        }
        let id = self.db.add_relation(&RelationRecord {
            id: 0,
            mod_id: mod_id.into(),
            kind,
            target_name: target.name,
            target_url: None,
            target_mod_id: Some(target_mod_id.into()),
            target_framework: None,
            source: "manual".into(),
            detail,
        })?;
        self.emit(EngineEvent::LibraryChanged);
        Ok(id)
    }

    pub fn remove_relation(&self, id: i64) -> Result<()> {
        self.db.delete_relation(id)?;
        self.emit(EngineEvent::LibraryChanged);
        Ok(())
    }

    pub fn scan_unmanaged(&self) -> Result<Vec<UnmanagedItem>> {
        self.with_ctx(library::scan_unmanaged)
    }

    /// Adds manually installed content to the library (files are not moved).
    pub fn adopt(&self, path: &str, name: Option<String>) -> Result<String> {
        let id = self.with_ctx_mut(|ctx| library::adopt(ctx, path, name.as_deref()))?;
        self.emit(EngineEvent::LibraryChanged);
        Ok(id)
    }

    /// Checks GameBanana for updates of installed mods. Returns how many have updates.
    pub fn check_updates(&self) -> Result<u32> {
        let emu = self.active()?.install.id;
        let mut count = 0;
        for m in self.db.list_mods(&emu)? {
            let Some(gb) = m.gb_mod_id else { continue };
            let info = match self.rt.block_on(self.gb.update_info(gb)) {
                Ok(i) => i,
                Err(e) => {
                    tracing::info!("update check for {} failed: {e}", m.name);
                    continue;
                }
            };
            let baseline = m.gb_date_updated.unwrap_or(m.installed_at);
            let available = info.date_updated > baseline || (info.version.is_some() && m.version.is_some() && info.version != m.version);
            if available {
                count += 1;
            }
            self.db.set_mod_update_info(&m.id, info.version.as_deref(), available, m.gb_date_updated)?;
            // Be gentle with GameBanana.
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        self.emit(EngineEvent::LibraryChanged);
        Ok(count)
    }

    /// Downloads the newest file of an installed GameBanana mod. When the submission has
    /// several current files and none matches the installed one by name, the frontend must
    /// let the user choose (`download_gb_file`).
    pub fn download_update(&self, mod_id: &str) -> Result<DownloadView> {
        let m = self.db.get_mod(mod_id)?.ok_or_else(|| SummError::NotFound(format!("mod {mod_id}")))?;
        let gb = m.gb_mod_id.ok_or_else(|| SummError::InvalidInput("this mod was not installed from GameBanana".into()))?;
        let details = self.gb_mod(gb)?;
        let file = match details.files.as_slice() {
            [] => return Err(SummError::NotFound("the submission has no downloadable files".into())),
            [one] => one.clone(),
            many => {
                let wanted = m.source_name.as_deref().map(release_stem).filter(|s| !s.is_empty());
                let mut hits: Vec<_> = many.iter().filter(|f| wanted.as_deref() == Some(release_stem(&f.file_name).as_str())).collect();
                hits.sort_by_key(|f| std::cmp::Reverse(f.date_added));
                hits.first().map(|f| (*f).clone()).ok_or_else(|| SummError::Conflict("this submission has several files; choose which one to download".into()))?
            }
        };
        let d = self.download_gb_file(gb, file.id)?;
        self.db.set_json(&update_target_key(&d.id), &m.id)?;
        Ok(d)
    }
}
