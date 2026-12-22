//! GameBanana browsing and downloads.

use summ_core::model::{DownloadView, GbCategory, GbFeed, GbModDetails, GbPage};
use summ_core::{Result, SummError};
use summ_downloads::DownloadRequest;
use summ_gamebanana::{GameBananaClient, IndexSort};

use crate::Engine;


impl Engine {
    pub fn gb_feed(&self, feed: GbFeed, page: u32) -> Result<GbPage> {
        let f = self.settings().mature_filter;
        self.rt.block_on(self.gb.feed(feed, page, f))
    }

    pub fn gb_category(&self, category_id: u64, sort: IndexSort, page: u32) -> Result<GbPage> {
        let f = self.settings().mature_filter;
        self.rt.block_on(self.gb.index(Some(category_id), sort, page, f))
    }

    pub fn gb_search(&self, query: &str, page: u32) -> Result<GbPage> {
        let f = self.settings().mature_filter;
        self.rt.block_on(self.gb.search(query, page, f))
    }

    pub fn gb_categories(&self) -> Result<Vec<GbCategory>> {
        self.rt.block_on(self.gb.categories())
    }

    pub fn gb_mod(&self, id: u64) -> Result<GbModDetails> {
        self.rt.block_on(self.gb.mod_details(id))
    }

    pub fn gb_file_listing(&self, file_id: u64) -> Result<Vec<String>> {
        self.rt.block_on(self.gb.file_listing(file_id))
    }

    /// Local path of a cached GameBanana image.
    pub fn gb_image(&self, url: &str) -> Result<String> {
        Ok(self.rt.block_on(self.gb.thumbnail(url))?.to_string_lossy().into_owned())
    }

    /// Queues a GameBanana file for download after checking it may be downloaded.
    pub fn download_gb_file(&self, mod_id: u64, file_id: u64) -> Result<DownloadView> {
        let details = self.gb_mod(mod_id)?;
        if !summ_gamebanana::passes_filter(details.summary.visibility, self.settings().mature_filter) {
            return Err(SummError::Unsupported("this submission is hidden by your mature content setting".into()));
        }
        let file = GameBananaClient::check_downloadable(&details, file_id)?;
        if let Some(existing) = self
            .downloads
            .list()
            .into_iter()
            .find(|d| d.gb_file_id == Some(file_id) && !d.state.is_terminal() && d.state != summ_core::model::DownloadState::Paused)
        {
            return Ok(existing);
        }
        self.downloads.enqueue(DownloadRequest {
            label: details.summary.name.clone(),
            url: file.download_url.clone(),
            file_name: file.file_name.clone(),
            expected_size: (file.size > 0).then_some(file.size),
            md5: file.md5.clone(),
            sha256: None,
            gb_mod_id: Some(mod_id),
            gb_file_id: Some(file_id),
            allowed_hosts: vec!["gamebanana.com".into()],
        })
    }

    pub fn downloads(&self) -> Vec<DownloadView> {
        self.downloads.list()
    }

    pub fn pause_download(&self, id: &str) -> Result<()> {
        self.downloads.pause(id)
    }

    pub fn resume_download(&self, id: &str) -> Result<()> {
        self.downloads.resume(id)
    }

    pub fn cancel_download(&self, id: &str) -> Result<()> {
        self.downloads.cancel(id)
    }

    pub fn remove_download(&self, id: &str, delete_file: bool) -> Result<()> {
        self.downloads.remove(id, delete_file)?;
        self.db.delete_value(&crate::install::update_target_key(id))
    }
}
