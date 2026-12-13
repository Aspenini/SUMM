//! GameBanana previews: fetched through the engine's image cache and decoded on worker threads.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use summ_engine::Engine;

use crate::app::{App, Job, wake};

const WORKERS: usize = 4;
/// Images are scaled down to this width; previews never show larger.
const MAX_WIDTH: u32 = 1280;

pub struct Images {
    pub ready: HashMap<String, Image>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    tx: Sender<String>,
}

impl Images {
    pub fn new(engine: Arc<Engine>, jobs: Sender<Job>) -> Self {
        let (tx, rx) = channel::<String>();
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..WORKERS {
            let rx = rx.clone();
            let engine = engine.clone();
            let jobs = jobs.clone();
            let _ = std::thread::Builder::new().name(format!("summ-images-{i}")).spawn(move || worker(rx, engine, jobs));
        }
        Images { ready: HashMap::new(), pending: HashSet::new(), failed: HashSet::new(), tx }
    }

    /// Returns the URL if the image is ready to show, and starts loading it otherwise.
    pub fn get(&mut self, url: &str) -> Option<String> {
        if self.ready.contains_key(url) {
            return Some(url.to_string());
        }
        if !self.failed.contains(url) && self.pending.insert(url.to_string()) {
            let _ = self.tx.send(url.to_string());
        }
        None
    }

    fn finish(&mut self, url: String, buf: Option<SharedPixelBuffer<Rgba8Pixel>>) {
        self.pending.remove(&url);
        match buf {
            Some(b) => {
                self.ready.insert(url, Image::from_rgba8(b));
            }
            None => {
                self.failed.insert(url);
            }
        }
    }
}

fn worker(rx: Arc<Mutex<Receiver<String>>>, engine: Arc<Engine>, jobs: Sender<Job>) {
    loop {
        let url = {
            let Ok(guard) = rx.lock() else { return };
            match guard.recv() {
                Ok(u) => u,
                Err(_) => return,
            }
        };
        let buf = engine.gb_image(&url).ok().and_then(|path| decode(&path));
        if buf.is_none() {
            tracing::debug!("could not load preview {url}");
        }
        let sent = jobs.send(Box::new(move |app: &mut App| app.images.finish(url, buf)));
        if sent.is_err() {
            return;
        }
        wake();
    }
}

/// Decodes a downloaded preview with size limits, since the file comes from the internet.
fn decode(path: &str) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let mut reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut img = reader.decode().ok()?;
    if img.width() > MAX_WIDTH {
        let h = (img.height() as u64 * MAX_WIDTH as u64 / img.width().max(1) as u64).max(1) as u32;
        img = img.resize_exact(MAX_WIDTH, h, image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height()))
}
