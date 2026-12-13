//! Profiles.

use summ_core::Result;
use summ_core::model::{EngineEvent, ProfileApplyReport, ProfileImportResult, ProfileView};
use summ_profiles as p;

use crate::Engine;

impl Engine {
    pub fn profiles(&self) -> Result<Vec<ProfileView>> {
        self.with_ctx(p::list)
    }

    pub fn create_profile(&self, name: &str, description: Option<String>, arc_workspace: Option<String>) -> Result<ProfileView> {
        let v = self.with_ctx(|ctx| p::create_from_current(ctx, name, description, arc_workspace))?;
        self.emit(EngineEvent::ProfilesChanged);
        Ok(v)
    }

    pub fn update_profile(&self, view: ProfileView) -> Result<ProfileView> {
        let v = self.with_ctx(|ctx| p::update(ctx, &view))?;
        self.emit(EngineEvent::ProfilesChanged);
        Ok(v)
    }

    pub fn delete_profile(&self, id: &str) -> Result<()> {
        self.with_ctx(|ctx| p::delete(ctx, id))?;
        self.emit(EngineEvent::ProfilesChanged);
        Ok(())
    }

    pub fn apply_profile(&self, id: &str) -> Result<ProfileApplyReport> {
        let r = self.with_ctx_mut(|ctx| p::apply(ctx, id))?;
        self.emit(EngineEvent::LibraryChanged);
        self.emit(EngineEvent::ProfilesChanged);
        Ok(r)
    }

    pub fn export_profile(&self, id: &str) -> Result<String> {
        self.with_ctx(|ctx| p::export(ctx, id))
    }

    pub fn import_profile(&self, json: &str) -> Result<ProfileImportResult> {
        let r = self.with_ctx(|ctx| p::import(ctx, json))?;
        self.emit(EngineEvent::ProfilesChanged);
        Ok(r)
    }

    pub fn add_mod_to_profile(&self, profile_id: &str, mod_id: &str) -> Result<()> {
        self.with_ctx(|ctx| p::add_mod(ctx, profile_id, mod_id))?;
        self.emit(EngineEvent::ProfilesChanged);
        Ok(())
    }
}
