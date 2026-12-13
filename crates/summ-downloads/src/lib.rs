//! Download manager.
//!
//! Downloads are written to `<downloads>/<id>/<file>.part` and renamed once complete and
//! verified (size, MD5 from GameBanana, SHA-256 from GitHub). Interrupted downloads resume with
//! HTTP `Range` requests when the server supports them. Downloaded files are only ever stored:
//! SUMM never opens or runs them; installation goes through archive inspection.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, RANGE};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use summ_core::model::{DownloadState, DownloadView};
use summ_core::{Result, SummError, now_unix};
use summ_database::Database;
use summ_github::http::network_error;
use tokio::io::AsyncWriteExt;
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;

/// Hard cap for any single download.
pub const MAX_DOWNLOAD: u64 = 16 * 1024 * 1024 * 1024;
const MAX_ATTEMPTS: u32 = 4;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DownloadRequest {
    pub label: String,
    pub url: String,
    pub file_name: String,
    pub expected_size: Option<u64>,
    pub md5: Option<String>,
    pub sha256: Option<String>,
    pub gb_mod_id: Option<u64>,
    pub gb_file_id: Option<u64>,
    /// Hosts (or parent domains) the URL may point to.
    pub allowed_hosts: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Stored {
    view: DownloadView,
    req: DownloadRequest,
}

pub type Listener = Arc<dyn Fn(&DownloadView) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    None,
    Pause,
    Cancel,
}

struct Job {
    view: DownloadView,
    req: DownloadRequest,
    token: Option<CancellationToken>,
    stop: Arc<Mutex<Stop>>,
    tx: watch::Sender<DownloadView>,
}

struct Inner {
    client: reqwest::Client,
    db: Arc<Database>,
    dir: PathBuf,
    rt: tokio::runtime::Handle,
    sem: Arc<Semaphore>,
    limit: Mutex<u32>,
    jobs: Mutex<HashMap<String, Job>>,
    listener: Mutex<Option<Listener>>,
}

#[derive(Clone)]
pub struct DownloadManager {
    inner: Arc<Inner>,
}

/// Makes a server-provided file name safe to use as a local file name.
pub fn sanitize_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_string();
    let cleaned = if cleaned.is_empty() { "download".to_string() } else { cleaned };
    cleaned.chars().take(150).collect()
}

fn host_allowed(url: &str, allowed: &[String]) -> Result<()> {
    let u = url::Url::parse(url).map_err(|_| SummError::InvalidInput(format!("invalid URL {url}")))?;
    if u.scheme() != "https" {
        return Err(SummError::InvalidInput("only HTTPS downloads are allowed".into()));
    }
    let host = u.host_str().unwrap_or_default().to_ascii_lowercase();
    if allowed.is_empty() || allowed.iter().any(|a| host == *a || host.ends_with(&format!(".{a}"))) {
        Ok(())
    } else {
        Err(SummError::InvalidInput(format!("downloads from {host} are not allowed")))
    }
}

impl DownloadManager {
    /// Creates the manager and loads history. Downloads that were running when SUMM exited
    /// become paused (and resumable).
    pub fn new(client: reqwest::Client, db: Arc<Database>, dir: PathBuf, rt: tokio::runtime::Handle, max_concurrent: u32) -> Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let limit = max_concurrent.clamp(1, 8);
        let inner = Arc::new(Inner {
            client,
            db: db.clone(),
            dir,
            rt,
            sem: Arc::new(Semaphore::new(limit as usize)),
            limit: Mutex::new(limit),
            jobs: Mutex::new(HashMap::new()),
            listener: Mutex::new(None),
        });
        let mut jobs = inner.jobs.lock();
        for json in db.list_downloads()? {
            let Ok(mut st) = serde_json::from_str::<Stored>(&json) else { continue };
            if matches!(st.view.state, DownloadState::Running | DownloadState::Queued | DownloadState::Verifying) {
                st.view.state = DownloadState::Paused;
                st.view.speed_bps = 0;
                st.view.eta_seconds = None;
            }
            let (tx, _) = watch::channel(st.view.clone());
            jobs.insert(st.view.id.clone(), Job { view: st.view, req: st.req, token: None, stop: Arc::new(Mutex::new(Stop::None)), tx });
        }
        drop(jobs);
        Ok(DownloadManager { inner })
    }

    pub fn set_listener(&self, l: Listener) {
        *self.inner.listener.lock() = Some(l);
    }

    pub fn set_max_concurrent(&self, n: u32) {
        let n = n.clamp(1, 8);
        let mut cur = self.inner.limit.lock();
        if n > *cur {
            self.inner.sem.add_permits((n - *cur) as usize);
        } else if n < *cur {
            self.inner.sem.forget_permits((*cur - n) as usize);
        }
        *cur = n;
    }

    pub fn list(&self) -> Vec<DownloadView> {
        let mut v: Vec<DownloadView> = self.inner.jobs.lock().values().map(|j| j.view.clone()).collect();
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        v
    }

    pub fn get(&self, id: &str) -> Option<DownloadView> {
        self.inner.jobs.lock().get(id).map(|j| j.view.clone())
    }

    pub fn request_of(&self, id: &str) -> Option<DownloadRequest> {
        self.inner.jobs.lock().get(id).map(|j| j.req.clone())
    }

    /// Subscribes to a download's state changes.
    pub fn watch(&self, id: &str) -> Option<watch::Receiver<DownloadView>> {
        self.inner.jobs.lock().get(id).map(|j| j.tx.subscribe())
    }

    /// Waits until the download reaches a terminal or paused state.
    pub async fn wait(&self, id: &str) -> Result<DownloadView> {
        let mut rx = self.watch(id).ok_or_else(|| SummError::NotFound(format!("download {id}")))?;
        loop {
            let v = rx.borrow().clone();
            if v.state.is_terminal() || v.state == DownloadState::Paused {
                return Ok(v);
            }
            if rx.changed().await.is_err() {
                return self.get(id).ok_or_else(|| SummError::NotFound(format!("download {id}")));
            }
        }
    }

    pub fn enqueue(&self, mut req: DownloadRequest) -> Result<DownloadView> {
        host_allowed(&req.url, &req.allowed_hosts)?;
        req.file_name = sanitize_file_name(&req.file_name);
        if let Some(s) = req.expected_size {
            if s > MAX_DOWNLOAD {
                return Err(SummError::InvalidInput("file is too large".into()));
            }
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let view = DownloadView {
            id: id.clone(),
            label: req.label.clone(),
            url: req.url.clone(),
            file_name: req.file_name.clone(),
            state: DownloadState::Queued,
            bytes_done: 0,
            bytes_total: req.expected_size,
            speed_bps: 0,
            eta_seconds: None,
            error: None,
            created_at: now_unix(),
            finished_at: None,
            gb_mod_id: req.gb_mod_id,
            gb_file_id: req.gb_file_id,
            local_path: None,
            resumable: false,
            attempts: 0,
        };
        let (tx, _) = watch::channel(view.clone());
        self.inner.jobs.lock().insert(id.clone(), Job { view: view.clone(), req, token: None, stop: Arc::new(Mutex::new(Stop::None)), tx });
        self.inner.persist(&id);
        self.inner.emit(&view);
        self.start(&id);
        Ok(view)
    }

    fn start(&self, id: &str) {
        let token = CancellationToken::new();
        {
            let mut jobs = self.inner.jobs.lock();
            let Some(job) = jobs.get_mut(id) else { return };
            job.token = Some(token.clone());
            *job.stop.lock() = Stop::None;
        }
        let inner = self.inner.clone();
        let id = id.to_string();
        self.inner.rt.spawn(async move { inner.run(id, token).await });
    }

    pub fn pause(&self, id: &str) -> Result<()> {
        self.stop(id, Stop::Pause)
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        self.stop(id, Stop::Cancel)
    }

    fn stop(&self, id: &str, how: Stop) -> Result<()> {
        let (token, idle) = {
            let jobs = self.inner.jobs.lock();
            let job = jobs.get(id).ok_or_else(|| SummError::NotFound(format!("download {id}")))?;
            if job.view.state.is_terminal() {
                return Ok(());
            }
            *job.stop.lock() = how;
            (job.token.clone(), job.view.state == DownloadState::Paused)
        };
        match token {
            Some(t) if !idle => t.cancel(),
            _ => {
                // Not running: apply directly.
                if how == Stop::Cancel {
                    self.inner.remove_files(id);
                    self.inner.update(id, |v| {
                        v.state = DownloadState::Cancelled;
                        v.finished_at = Some(now_unix());
                        v.resumable = false;
                    });
                }
            }
        }
        Ok(())
    }

    /// Resumes a paused download or retries a failed one.
    pub fn resume(&self, id: &str) -> Result<()> {
        let state = self.get(id).ok_or_else(|| SummError::NotFound(format!("download {id}")))?.state;
        match state {
            DownloadState::Paused | DownloadState::Failed | DownloadState::Cancelled => {
                self.inner.update(id, |v| {
                    v.state = DownloadState::Queued;
                    v.error = None;
                    v.finished_at = None;
                    v.attempts = 0;
                });
                self.start(id);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Forgets a download. Its file is deleted when `delete_file` is set.
    pub fn remove(&self, id: &str, delete_file: bool) -> Result<()> {
        let _ = self.cancel(id);
        if delete_file {
            self.inner.remove_files(id);
        }
        self.inner.jobs.lock().remove(id);
        self.inner.db.delete_download(id)
    }

    /// Removes finished downloads older than `keep_days` (and their files).
    pub fn cleanup(&self, keep_days: u32) -> Result<usize> {
        let cutoff = now_unix() - keep_days as i64 * 86_400;
        let old: Vec<String> = self
            .inner
            .jobs
            .lock()
            .values()
            .filter(|j| j.view.state.is_terminal() && j.view.finished_at.unwrap_or(0) < cutoff)
            .map(|j| j.view.id.clone())
            .collect();
        for id in &old {
            self.remove(id, true)?;
        }
        Ok(old.len())
    }
}

impl Inner {
    fn emit(&self, v: &DownloadView) {
        let l = self.listener.lock().clone();
        if let Some(l) = l {
            l(v);
        }
    }

    fn persist(&self, id: &str) {
        let stored = {
            let jobs = self.jobs.lock();
            jobs.get(id).map(|j| Stored { view: j.view.clone(), req: j.req.clone() })
        };
        if let Some(st) = stored {
            if let Ok(json) = serde_json::to_string(&st) {
                let state = serde_json::to_value(st.view.state).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                if let Err(e) = self.db.put_download(id, &state, &json, st.view.created_at, st.view.finished_at) {
                    tracing::warn!("could not save download {id}: {e}");
                }
            }
        }
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut DownloadView)) -> Option<DownloadView> {
        let (view, persist) = {
            let mut jobs = self.jobs.lock();
            let job = jobs.get_mut(id)?;
            let before = job.view.state;
            f(&mut job.view);
            let _ = job.tx.send(job.view.clone());
            (job.view.clone(), before != job.view.state || job.view.state.is_terminal())
        };
        if persist {
            self.persist(id);
        }
        self.emit(&view);
        Some(view)
    }

    fn job_dir(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    fn remove_files(&self, id: &str) {
        let d = self.job_dir(id);
        if d.exists() {
            if let Err(e) = std::fs::remove_dir_all(&d) {
                tracing::warn!("could not remove {}: {e}", d.display());
            }
        }
    }

    async fn run(self: Arc<Self>, id: String, token: CancellationToken) {
        let permit = tokio::select! {
            p = self.sem.clone().acquire_owned() => p,
            _ = token.cancelled() => { self.finish_stopped(&id); return; }
        };
        let Ok(_permit) = permit else { return };
        let Some(req) = self.jobs.lock().get(&id).map(|j| j.req.clone()) else { return };
        let mut attempt = 0;
        loop {
            attempt += 1;
            self.update(&id, |v| {
                v.state = DownloadState::Running;
                v.attempts = attempt;
                v.error = None;
            });
            match self.transfer(&id, &req, &token).await {
                Ok(path) => {
                    self.update(&id, |v| v.state = DownloadState::Verifying);
                    let check = {
                        let req = req.clone();
                        let path = path.clone();
                        tokio::task::spawn_blocking(move || verify(&path, &req)).await
                    };
                    match check {
                        Ok(Ok(())) => {
                            let final_path = self.job_dir(&id).join(&req.file_name);
                            let r = tokio::fs::rename(&path, &final_path).await;
                            match r {
                                Ok(()) => {
                                    self.update(&id, |v| {
                                        v.state = DownloadState::Completed;
                                        v.finished_at = Some(now_unix());
                                        v.local_path = Some(final_path.to_string_lossy().into_owned());
                                        v.speed_bps = 0;
                                        v.eta_seconds = Some(0);
                                    });
                                }
                                Err(e) => self.fail(&id, &format!("could not save the file: {e}")),
                            }
                        }
                        Ok(Err(e)) => {
                            let _ = tokio::fs::remove_file(&path).await;
                            self.fail(&id, &e.to_string());
                        }
                        Err(e) => self.fail(&id, &format!("verification failed: {e}")),
                    }
                    return;
                }
                Err(SummError::Cancelled) => {
                    self.finish_stopped(&id);
                    return;
                }
                Err(e) if e.is_transient() && attempt < MAX_ATTEMPTS => {
                    let wait = Duration::from_secs(2u64.pow(attempt));
                    tracing::info!("download {id} failed ({e}); retrying in {}s", wait.as_secs());
                    self.update(&id, |v| v.error = Some(format!("{e} — retrying")));
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = token.cancelled() => { self.finish_stopped(&id); return; }
                    }
                }
                Err(e) => {
                    self.fail(&id, &e.to_string());
                    return;
                }
            }
        }
    }

    fn fail(&self, id: &str, msg: &str) {
        self.update(id, |v| {
            v.state = DownloadState::Failed;
            v.error = Some(msg.to_string());
            v.finished_at = Some(now_unix());
            v.speed_bps = 0;
            v.eta_seconds = None;
        });
    }

    fn finish_stopped(&self, id: &str) {
        let how = self.jobs.lock().get(id).map(|j| *j.stop.lock()).unwrap_or(Stop::Cancel);
        if how == Stop::Pause {
            self.update(id, |v| {
                v.state = DownloadState::Paused;
                v.speed_bps = 0;
                v.eta_seconds = None;
            });
        } else {
            self.remove_files(id);
            self.update(id, |v| {
                v.state = DownloadState::Cancelled;
                v.finished_at = Some(now_unix());
                v.resumable = false;
                v.bytes_done = 0;
            });
        }
    }

    /// Streams the body into the `.part` file, resuming if possible. Returns the part path.
    async fn transfer(&self, id: &str, req: &DownloadRequest, token: &CancellationToken) -> Result<PathBuf> {
        let dir = self.job_dir(id);
        tokio::fs::create_dir_all(&dir).await?;
        let part = dir.join(format!("{}.part", req.file_name));
        let have = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);

        let mut rb = self.client.get(&req.url);
        if have > 0 {
            rb = rb.header(RANGE, format!("bytes={have}-"));
        }
        let mut resp = tokio::select! {
            r = rb.send() => r.map_err(network_error)?,
            _ = token.cancelled() => return Err(SummError::Cancelled),
        };
        let status = resp.status();
        let (mut done, total, append) = if status == StatusCode::PARTIAL_CONTENT && have > 0 {
            let total = resp
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit('/').next())
                .and_then(|t| t.parse::<u64>().ok())
                .or(req.expected_size);
            (have, total, true)
        } else if status == StatusCode::RANGE_NOT_SATISFIABLE && have > 0 && req.expected_size == Some(have) {
            return Ok(part);
        } else if status.is_success() {
            (0, resp.content_length().or(req.expected_size), false)
        } else {
            return Err(SummError::Http { status: status.as_u16(), message: status.canonical_reason().unwrap_or("download failed").into() });
        };
        if total.is_some_and(|t| t > MAX_DOWNLOAD) {
            return Err(SummError::Integrity("the file is larger than SUMM allows".into()));
        }
        let accepts_ranges = append || resp.headers().get("accept-ranges").and_then(|v| v.to_str().ok()) == Some("bytes");
        self.update(id, |v| {
            v.bytes_done = done;
            v.bytes_total = total;
            v.resumable = accepts_ranges;
        });

        let mut file = tokio::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(&part).await?;
        let started = Instant::now();
        let start_bytes = done;
        let mut last = Instant::now();
        let mut speed = 0f64;
        let limit = req.expected_size.map(|s| s + 1024 * 1024).unwrap_or(MAX_DOWNLOAD);
        loop {
            let chunk = tokio::select! {
                c = resp.chunk() => c.map_err(network_error)?,
                _ = token.cancelled() => { file.flush().await?; return Err(SummError::Cancelled); }
            };
            let Some(chunk) = chunk else { break };
            file.write_all(&chunk).await?;
            done += chunk.len() as u64;
            if done > limit {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return Err(SummError::Integrity("the server sent more data than expected".into()));
            }
            if last.elapsed() >= Duration::from_millis(250) {
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                let inst = (done - start_bytes) as f64 / elapsed;
                speed = if speed == 0.0 { inst } else { speed * 0.7 + inst * 0.3 };
                let eta = total.filter(|_| speed > 1.0).map(|t| (t.saturating_sub(done) as f64 / speed) as u64);
                let s = speed as u64;
                self.update(id, |v| {
                    v.bytes_done = done;
                    v.speed_bps = s;
                    v.eta_seconds = eta;
                });
                last = Instant::now();
            }
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        if let Some(t) = total {
            if done != t {
                return Err(SummError::Network(format!("connection closed early ({done} of {t} bytes)")));
            }
        }
        self.update(id, |v| v.bytes_done = done);
        Ok(part)
    }
}

/// Verifies size and checksums of a completed file.
pub fn verify(path: &Path, req: &DownloadRequest) -> Result<()> {
    let meta = std::fs::metadata(path)?;
    if let Some(s) = req.expected_size {
        if meta.len() != s {
            return Err(SummError::Integrity(format!("size mismatch: expected {s} bytes, got {}", meta.len())));
        }
    }
    if req.md5.is_none() && req.sha256.is_none() {
        return Ok(());
    }
    let mut f = std::fs::File::open(path)?;
    let mut md5 = md5::Md5::new();
    let mut sha = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if req.md5.is_some() {
            md5.update(&buf[..n]);
        }
        if req.sha256.is_some() {
            sha.update(&buf[..n]);
        }
    }
    if let Some(expected) = &req.md5 {
        let got = hex::encode(md5.finalize());
        if !got.eq_ignore_ascii_case(expected) {
            return Err(SummError::Integrity(format!("MD5 mismatch (expected {expected}, got {got}); the download may be corrupted")));
        }
    }
    if let Some(expected) = &req.sha256 {
        let got = hex::encode(sha.finalize());
        if !got.eq_ignore_ascii_case(expected) {
            return Err(SummError::Integrity(format!("SHA-256 mismatch (expected {expected}, got {got})")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_hosts() {
        assert_eq!(sanitize_file_name("../../evil.zip"), "evil.zip");
        assert_eq!(sanitize_file_name("a<b>.zip"), "a_b_.zip");
        assert_eq!(sanitize_file_name(".."), "download");
        let gb = vec!["gamebanana.com".to_string()];
        assert!(host_allowed("https://gamebanana.com/dl/1", &gb).is_ok());
        assert!(host_allowed("https://files.gamebanana.com/x", &gb).is_ok());
        assert!(host_allowed("https://notgamebanana.com/x", &gb).is_err());
        assert!(host_allowed("http://gamebanana.com/dl/1", &gb).is_err());
    }

    #[test]
    fn verifies_checksums() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f");
        std::fs::write(&p, b"hello").unwrap();
        let mut req = DownloadRequest {
            label: "x".into(),
            url: "https://x".into(),
            file_name: "f".into(),
            expected_size: Some(5),
            md5: Some("5d41402abc4b2a76b9719d911017c592".into()),
            sha256: Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".into()),
            gb_mod_id: None,
            gb_file_id: None,
            allowed_hosts: vec![],
        };
        verify(&p, &req).unwrap();
        req.md5 = Some("00000000000000000000000000000000".into());
        assert!(verify(&p, &req).is_err());
    }

    /// Serves `body`, honoring `Range`; the first full request is cut off halfway.
    fn serve(body: Vec<u8>) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{BufRead, BufReader, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let n = h.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut range_start = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        range_start = v.trim().trim_end_matches('-').parse().unwrap_or(0);
                    }
                }
                let total = body.len();
                if range_start > 0 {
                    let part = &body[range_start..];
                    let _ = write!(
                        stream,
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                        part.len(), range_start, total - 1, total
                    );
                    let _ = stream.write_all(part);
                } else {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n");
                    let cut = if n == 0 { total / 2 } else { total };
                    let _ = stream.write_all(&body[..cut]);
                }
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/file.zip"), hits)
    }

    #[test]
    fn resumes_after_connection_loss() {
        let body: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
        let sha = hex::encode(sha2::Sha256::digest(&body));
        let (url, hits) = serve(body.clone());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open_in_memory().unwrap());
        let mgr = DownloadManager::new(reqwest::Client::new(), db.clone(), dir.path().to_path_buf(), rt.handle().clone(), 2).unwrap();
        // Bypass the HTTPS-only check of enqueue for the local test server.
        let req = DownloadRequest {
            label: "t".into(),
            url,
            file_name: "file.zip".into(),
            expected_size: Some(body.len() as u64),
            md5: None,
            sha256: Some(sha),
            gb_mod_id: None,
            gb_file_id: None,
            allowed_hosts: vec![],
        };
        let id = "test".to_string();
        let view = DownloadView {
            id: id.clone(), label: "t".into(), url: req.url.clone(), file_name: req.file_name.clone(), state: DownloadState::Queued,
            bytes_done: 0, bytes_total: req.expected_size, speed_bps: 0, eta_seconds: None, error: None, created_at: now_unix(),
            finished_at: None, gb_mod_id: None, gb_file_id: None, local_path: None, resumable: false, attempts: 0,
        };
        let (tx, _) = watch::channel(view.clone());
        mgr.inner.jobs.lock().insert(id.clone(), Job { view, req, token: None, stop: Arc::new(Mutex::new(Stop::None)), tx });
        mgr.start(&id);
        let done = rt.block_on(async { tokio::time::timeout(Duration::from_secs(60), mgr.wait(&id)).await }).unwrap().unwrap();
        assert_eq!(done.state, DownloadState::Completed, "{:?}", done.error);
        assert!(done.attempts >= 2);
        assert!(hits.load(std::sync::atomic::Ordering::SeqCst) >= 2);
        let got = std::fs::read(done.local_path.unwrap()).unwrap();
        assert_eq!(got, body);
        // History survives a restart.
        drop(mgr);
        let mgr = DownloadManager::new(reqwest::Client::new(), db, dir.path().to_path_buf(), rt.handle().clone(), 2).unwrap();
        assert_eq!(mgr.get(&id).unwrap().state, DownloadState::Completed);
    }
}
