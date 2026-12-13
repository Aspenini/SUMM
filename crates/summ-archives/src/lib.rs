//! Safe inspection and extraction of mod archives.
//!
//! Every entry name is converted to a [`StoragePath`] before anything else happens, which
//! rejects absolute paths, drive prefixes and `..` traversal. Symbolic links are never
//! extracted. Extraction counts the bytes actually produced (not the sizes declared in the
//! archive headers) and aborts when limits are exceeded, which defeats archive bombs that
//! lie about their contents. Archives are always extracted into a SUMM-owned staging
//! directory, never into emulator data.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use summ_core::{Result, StoragePath, SummError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    Rar,
    Directory,
}

impl ArchiveFormat {
    pub fn label(&self) -> &'static str {
        match self {
            ArchiveFormat::Zip => "ZIP",
            ArchiveFormat::SevenZip => "7z",
            ArchiveFormat::Rar => "RAR",
            ArchiveFormat::Directory => "directory",
        }
    }
}

/// Limits enforced during inspection and extraction.
#[derive(Clone, Debug)]
pub struct Limits {
    pub max_entries: usize,
    pub max_total_bytes: u64,
    pub max_file_bytes: u64,
    /// Maximum expansion ratio (uncompressed / compressed) for entries above 1 MiB.
    pub max_ratio: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_entries: 250_000,
            // Full modpacks can be large; 40 GiB is far beyond any legitimate Smash mod.
            max_total_bytes: 40 * 1024 * 1024 * 1024,
            max_file_bytes: 16 * 1024 * 1024 * 1024,
            max_ratio: 1_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub path: StoragePath,
    pub size: u64,
    pub compressed_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RejectedEntry {
    pub raw_name: String,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct ArchiveListing {
    pub format: ArchiveFormat,
    /// Regular files only; directories are implied by file paths.
    pub entries: Vec<ArchiveEntry>,
    pub rejected: Vec<RejectedEntry>,
    pub total_size: u64,
    /// Files that look like programs or installers. They are never executed and are
    /// skipped by default during installation.
    pub executables: Vec<StoragePath>,
    /// Archives nested inside this archive.
    pub nested_archives: Vec<StoragePath>,
    pub encrypted: bool,
}

const EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe", "msi", "bat", "cmd", "com", "scr", "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta", "sh",
    "command", "app", "dmg", "pkg", "apk", "jar", "appimage", "run", "deb", "rpm", "lnk", "reg",
    "dll", "so", "dylib",
];
const ARCHIVE_EXTENSIONS: &[&str] = &["zip", "7z", "rar", "tar", "gz", "xz", "bz2", "zst"];

pub fn is_executable_name(p: &StoragePath) -> bool {
    p.extension().is_some_and(|e| EXECUTABLE_EXTENSIONS.contains(&e.as_str()))
}

fn is_archive_name(p: &StoragePath) -> bool {
    p.extension().is_some_and(|e| ARCHIVE_EXTENSIONS.contains(&e.as_str()))
}

/// Detects the format from magic bytes (not from the file extension).
pub fn detect_format(path: &Path) -> Result<ArchiveFormat> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(SummError::UnsafeArchive(format!("{} is a symbolic link", path.display())));
    }
    if meta.is_dir() {
        return Ok(ArchiveFormat::Directory);
    }
    let mut magic = [0u8; 8];
    let n = File::open(path)?.read(&mut magic)?;
    let m = &magic[..n];
    if m.starts_with(b"PK\x03\x04") || m.starts_with(b"PK\x05\x06") {
        Ok(ArchiveFormat::Zip)
    } else if m.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        Ok(ArchiveFormat::SevenZip)
    } else if m.starts_with(b"Rar!\x1a\x07") {
        Ok(ArchiveFormat::Rar)
    } else {
        Err(SummError::Archive(format!("{} is not a supported archive (ZIP, 7z, RAR)", path.display())))
    }
}

struct Collector<'a> {
    limits: &'a Limits,
    listing: ArchiveListing,
}

impl<'a> Collector<'a> {
    fn new(format: ArchiveFormat, limits: &'a Limits) -> Self {
        Collector {
            limits,
            listing: ArchiveListing {
                format,
                entries: Vec::new(),
                rejected: Vec::new(),
                total_size: 0,
                executables: Vec::new(),
                nested_archives: Vec::new(),
                encrypted: false,
            },
        }
    }

    fn reject(&mut self, raw: &str, reason: impl Into<String>) {
        self.listing.rejected.push(RejectedEntry { raw_name: raw.to_string(), reason: reason.into() });
    }

    /// Validates one file entry. Returns the sanitized path when it is acceptable.
    fn file(&mut self, raw: &str, size: u64, compressed: u64) -> Result<Option<StoragePath>> {
        let path = match StoragePath::parse(raw) {
            Ok(p) if !p.is_root() => p,
            Ok(_) => {
                self.reject(raw, "empty path");
                return Ok(None);
            }
            Err(e) => {
                self.reject(raw, e.to_string());
                return Ok(None);
            }
        };
        if is_metadata_junk(&path) {
            return Ok(None);
        }
        if self.listing.entries.len() >= self.limits.max_entries {
            return Err(SummError::UnsafeArchive(format!(
                "archive has more than {} entries",
                self.limits.max_entries
            )));
        }
        if size > self.limits.max_file_bytes {
            return Err(SummError::UnsafeArchive(format!("{path} declares {size} bytes, above the per-file limit")));
        }
        if compressed > 0 && size > 1024 * 1024 && size / compressed.max(1) > self.limits.max_ratio {
            return Err(SummError::UnsafeArchive(format!(
                "{path} expands {}x, which looks like a decompression bomb",
                size / compressed.max(1)
            )));
        }
        self.listing.total_size = self.listing.total_size.saturating_add(size);
        if self.listing.total_size > self.limits.max_total_bytes {
            return Err(SummError::UnsafeArchive("archive expands beyond the total size limit".into()));
        }
        if is_executable_name(&path) {
            self.listing.executables.push(path.clone());
        }
        if is_archive_name(&path) {
            self.listing.nested_archives.push(path.clone());
        }
        self.listing.entries.push(ArchiveEntry { path: path.clone(), size, compressed_size: compressed });
        Ok(Some(path))
    }

    fn finish(mut self) -> Result<ArchiveListing> {
        // Duplicate names (case-insensitively) would silently overwrite each other on
        // case-insensitive filesystems; keep the first and report the rest.
        let mut seen = std::collections::HashSet::new();
        let mut kept = Vec::with_capacity(self.listing.entries.len());
        for e in std::mem::take(&mut self.listing.entries) {
            if seen.insert(e.path.to_lowercase()) {
                kept.push(e);
            } else {
                self.listing.rejected.push(RejectedEntry {
                    raw_name: e.path.to_string(),
                    reason: "duplicate path (differs only by letter case)".into(),
                });
            }
        }
        self.listing.entries = kept;
        Ok(self.listing)
    }
}

/// OS metadata files that are never part of a mod.
fn is_metadata_junk(p: &StoragePath) -> bool {
    p.components().any(|c| c == "__MACOSX" || c == ".DS_Store" || c.eq_ignore_ascii_case("Thumbs.db") || c.eq_ignore_ascii_case("desktop.ini"))
}

const S_IFMT: u32 = 0o170000;
const S_IFLNK: u32 = 0o120000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// Lists an archive without extracting it.
pub fn inspect(path: &Path, limits: &Limits) -> Result<ArchiveListing> {
    let format = detect_format(path)?;
    match format {
        ArchiveFormat::Zip => inspect_zip(path, limits),
        ArchiveFormat::SevenZip => inspect_7z(path, limits),
        ArchiveFormat::Rar => inspect_rar(path, limits),
        ArchiveFormat::Directory => inspect_dir(path, limits),
    }
}

fn zip_err(e: zip::result::ZipError) -> SummError {
    SummError::Archive(format!("ZIP: {e}"))
}

fn inspect_zip(path: &Path, limits: &Limits) -> Result<ArchiveListing> {
    let mut zip = zip::ZipArchive::new(File::open(path)?).map_err(zip_err)?;
    let mut c = Collector::new(ArchiveFormat::Zip, limits);
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i).map_err(zip_err)?;
        let raw = f.name().map_err(zip_err)?.to_string();
        if f.encrypted() {
            c.listing.encrypted = true;
        }
        if f.unix_mode().is_some_and(|m| m & S_IFMT == S_IFLNK) {
            c.reject(&raw, "symbolic link");
            continue;
        }
        if f.is_dir() {
            continue;
        }
        c.file(&raw, f.size(), f.compressed_size())?;
    }
    c.finish()
}

fn inspect_7z(path: &Path, limits: &Limits) -> Result<ArchiveListing> {
    let archive = sevenz_rust2::Archive::open(path).map_err(|e| SummError::Archive(format!("7z: {e}")))?;
    let mut c = Collector::new(ArchiveFormat::SevenZip, limits);
    // 7z does not store per-file compressed sizes in solid blocks; use the total ratio.
    let packed: u64 = archive.pack_sizes().iter().sum();
    let unpacked: u64 = archive.files.iter().map(|f| f.size).sum();
    if packed > 0 && unpacked > 64 * 1024 * 1024 && unpacked / packed > limits.max_ratio {
        return Err(SummError::UnsafeArchive("7z archive expansion ratio looks like a decompression bomb".into()));
    }
    for (idx, f) in archive.files.iter().enumerate() {
        if f.is_directory() || f.is_anti_item() {
            continue;
        }
        if is_7z_link(f) {
            c.reject(f.name(), "symbolic link or reparse point");
            continue;
        }
        if archive.is_file_encrypted(idx) {
            c.listing.encrypted = true;
        }
        c.file(f.name(), f.size(), 0)?;
    }
    c.finish()
}

fn is_7z_link(f: &sevenz_rust2::ArchiveEntry) -> bool {
    if !f.has_windows_attributes {
        return false;
    }
    let attrs = f.windows_attributes();
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return true;
    }
    // p7zip stores the Unix mode in the high 16 bits when bit 0x8000 is set.
    attrs & 0x8000 != 0 && ((attrs >> 16) & S_IFMT) == S_IFLNK
}

#[cfg(feature = "rar")]
fn rar_is_link(h: &unrar::FileHeader) -> bool {
    h.file_attr & FILE_ATTRIBUTE_REPARSE_POINT != 0 && h.file_attr & 0x10 == 0
        || (h.file_attr & S_IFMT) == S_IFLNK
}

#[cfg(feature = "rar")]
fn inspect_rar(path: &Path, limits: &Limits) -> Result<ArchiveListing> {
    let archive = unrar::Archive::new(path)
        .open_for_listing()
        .map_err(|e| SummError::Archive(format!("RAR: {e}")))?;
    let mut c = Collector::new(ArchiveFormat::Rar, limits);
    for entry in archive {
        let h = entry.map_err(|e| SummError::Archive(format!("RAR: {e}")))?;
        let raw = h.filename.to_string_lossy().to_string();
        if h.is_encrypted() {
            c.listing.encrypted = true;
        }
        if h.is_directory() {
            continue;
        }
        if rar_is_link(&h) {
            c.reject(&raw, "symbolic link");
            continue;
        }
        c.file(&raw, h.unpacked_size, 0)?;
    }
    c.finish()
}

#[cfg(not(feature = "rar"))]
fn inspect_rar(_path: &Path, _limits: &Limits) -> Result<ArchiveListing> {
    Err(SummError::Unsupported(
        "RAR archives are not supported in this build; extract it with another tool and import the folder".into(),
    ))
}

fn inspect_dir(path: &Path, limits: &Limits) -> Result<ArchiveListing> {
    let mut c = Collector::new(ArchiveFormat::Directory, limits);
    for entry in walkdir::WalkDir::new(path).follow_links(false) {
        let entry = entry.map_err(|e| SummError::Archive(format!("reading directory: {e}")))?;
        if entry.path_is_symlink() {
            let raw = entry.path().strip_prefix(path).unwrap_or(entry.path()).to_string_lossy().to_string();
            c.reject(&raw, "symbolic link");
            continue;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry.path().strip_prefix(path).map_err(|_| SummError::Archive("walk escaped root".into()))?;
        let raw = rel.to_string_lossy().to_string();
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        c.file(&raw, size, 0)?;
    }
    c.finish()
}

/// Files placed in a staging directory, ready for installation.
#[derive(Clone, Debug)]
pub struct StagedTree {
    pub root: PathBuf,
    pub files: Vec<ArchiveEntry>,
    /// Whether `root` is SUMM-owned staging (deleted after use) or the user's own directory.
    pub owned: bool,
    pub listing: ArchiveListing,
}

impl StagedTree {
    pub fn native_path(&self, p: &StoragePath) -> PathBuf {
        p.to_native(&self.root)
    }

    pub fn open(&self, p: &StoragePath) -> Result<File> {
        Ok(File::open(self.native_path(p))?)
    }

    /// Removes SUMM-owned staging data.
    pub fn cleanup(&self) {
        if self.owned {
            if let Err(e) = fs::remove_dir_all(&self.root) {
                tracing::warn!("failed to remove staging directory {}: {e}", self.root.display());
            }
        }
    }
}

/// Progress callback `(bytes_done, bytes_total)`; return `false` to cancel.
pub type ExtractProgress<'a> = &'a mut dyn FnMut(u64, u64) -> bool;

/// A writer that enforces the byte budget while extraction runs.
struct BudgetWriter<'a> {
    inner: io::BufWriter<File>,
    written: u64,
    file_limit: u64,
    total: &'a mut u64,
    total_limit: u64,
}

impl Write for BudgetWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.written += buf.len() as u64;
        *self.total += buf.len() as u64;
        if self.written > self.file_limit || *self.total > self.total_limit {
            return Err(io::Error::other("extraction exceeded the size limit"));
        }
        self.inner.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn copy_limited(
    reader: &mut dyn Read,
    dest: &Path,
    declared: u64,
    limits: &Limits,
    total: &mut u64,
    grand_total: u64,
    progress: &mut Option<ExtractProgress<'_>>,
) -> Result<u64> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = File::create(dest)?;
    // Allow a small slack over the declared size; anything beyond is a lying header.
    let file_limit = declared.saturating_add(64 * 1024).min(limits.max_file_bytes);
    let mut w = BudgetWriter { inner: io::BufWriter::new(file), written: 0, file_limit, total, total_limit: limits.max_total_bytes };
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(SummError::Archive(format!("decompression failed: {e}"))),
        };
        w.write_all(&buf[..n]).map_err(|e| SummError::UnsafeArchive(format!("{}: {e}", dest.display())))?;
        if let Some(cb) = progress.as_mut() {
            if !cb(*w.total, grand_total) {
                return Err(SummError::Cancelled);
            }
        }
    }
    w.flush()?;
    Ok(w.written)
}

/// Extracts an archive into `staging_dir` (which must not exist yet or be empty).
pub fn extract(
    archive: &Path,
    staging_dir: &Path,
    limits: &Limits,
    mut progress: Option<ExtractProgress<'_>>,
) -> Result<StagedTree> {
    let listing = inspect(archive, limits)?;
    if listing.encrypted {
        return Err(SummError::Unsupported("password-protected archives are not supported".into()));
    }
    if listing.format == ArchiveFormat::Directory {
        // Directories are used in place, read-only.
        return Ok(StagedTree {
            root: archive.to_path_buf(),
            files: listing.entries.clone(),
            owned: false,
            listing,
        });
    }
    if staging_dir.exists() && fs::read_dir(staging_dir)?.next().is_some() {
        return Err(SummError::Archive(format!("staging directory {} is not empty", staging_dir.display())));
    }
    fs::create_dir_all(staging_dir)?;
    let wanted: std::collections::HashMap<String, ArchiveEntry> =
        listing.entries.iter().map(|e| (e.path.as_str().to_string(), e.clone())).collect();
    let grand_total = listing.total_size;
    let mut total = 0u64;
    let mut extracted = Vec::new();

    let result = (|| -> Result<()> {
        match listing.format {
            ArchiveFormat::Zip => {
                let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(zip_err)?;
                for i in 0..zip.len() {
                    let mut f = zip.by_index(i).map_err(zip_err)?;
                    if f.is_dir() {
                        continue;
                    }
                    let name = f.name().map_err(zip_err)?.to_string();
                    let Ok(p) = StoragePath::parse(&name) else { continue };
                    let Some(entry) = wanted.get(p.as_str()) else { continue };
                    let dest = p.to_native(staging_dir);
                    let size = copy_limited(&mut f, &dest, entry.size, limits, &mut total, grand_total, &mut progress)?;
                    extracted.push(ArchiveEntry { path: p, size, compressed_size: entry.compressed_size });
                }
                Ok(())
            }
            ArchiveFormat::SevenZip => {
                let mut reader = sevenz_rust2::ArchiveReader::open(archive, sevenz_rust2::Password::empty())
                    .map_err(|e| SummError::Archive(format!("7z: {e}")))?;
                let mut failure: Option<SummError> = None;
                reader
                    .for_each_entries_with_decision(|entry, r| {
                        if entry.is_directory() || !entry.has_stream() {
                            return Ok(sevenz_rust2::EntryDecision::Continue);
                        }
                        let Ok(p) = StoragePath::parse(entry.name()) else {
                            return Ok(sevenz_rust2::EntryDecision::Continue);
                        };
                        let Some(e) = wanted.get(p.as_str()) else {
                            return Ok(sevenz_rust2::EntryDecision::Continue);
                        };
                        let dest = p.to_native(staging_dir);
                        match copy_limited(r, &dest, e.size, limits, &mut total, grand_total, &mut progress) {
                            Ok(size) => {
                                extracted.push(ArchiveEntry { path: p, size, compressed_size: 0 });
                                Ok(sevenz_rust2::EntryDecision::Continue)
                            }
                            Err(err) => {
                                failure = Some(err);
                                Ok(sevenz_rust2::EntryDecision::Stop)
                            }
                        }
                    })
                    .map_err(|e| SummError::Archive(format!("7z: {e}")))?;
                match failure {
                    Some(e) => Err(e),
                    None => Ok(()),
                }
            }
            ArchiveFormat::Rar => extract_rar(archive, staging_dir, &wanted, limits, &mut total, grand_total, &mut progress, &mut extracted),
            ArchiveFormat::Directory => unreachable!(),
        }
    })();

    if let Err(e) = result {
        let _ = fs::remove_dir_all(staging_dir);
        return Err(e);
    }
    extracted.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(StagedTree { root: staging_dir.to_path_buf(), files: extracted, owned: true, listing })
}

#[cfg(feature = "rar")]
#[allow(clippy::too_many_arguments)]
fn extract_rar(
    archive: &Path,
    staging_dir: &Path,
    wanted: &std::collections::HashMap<String, ArchiveEntry>,
    limits: &Limits,
    total: &mut u64,
    grand_total: u64,
    progress: &mut Option<ExtractProgress<'_>>,
    extracted: &mut Vec<ArchiveEntry>,
) -> Result<()> {
    let rar_err = |e: unrar::error::UnrarError| SummError::Archive(format!("RAR: {e}"));
    let mut open = unrar::Archive::new(archive).open_for_processing().map_err(rar_err)?;
    while let Some(header) = open.read_header().map_err(rar_err)? {
        let h = header.entry();
        let raw = h.filename.to_string_lossy().to_string();
        let target = StoragePath::parse(&raw).ok().filter(|p| wanted.contains_key(p.as_str()));
        if h.is_directory() || rar_is_link(h) || target.is_none() {
            open = header.skip().map_err(rar_err)?;
            continue;
        }
        let p = target.unwrap();
        let declared = wanted[p.as_str()].size;
        if declared > limits.max_file_bytes || total.saturating_add(declared) > limits.max_total_bytes {
            return Err(SummError::UnsafeArchive(format!("{p} exceeds the extraction size limit")));
        }
        let dest = p.to_native(staging_dir);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        open = header.extract_to(&dest).map_err(rar_err)?;
        let size = fs::symlink_metadata(&dest)?.len();
        if size > declared.saturating_add(64 * 1024) {
            return Err(SummError::UnsafeArchive(format!("{p} expanded beyond its declared size")));
        }
        *total += size;
        if let Some(cb) = progress.as_mut() {
            if !cb(*total, grand_total) {
                return Err(SummError::Cancelled);
            }
        }
        extracted.push(ArchiveEntry { path: p, size, compressed_size: 0 });
    }
    Ok(())
}

#[cfg(not(feature = "rar"))]
#[allow(clippy::too_many_arguments)]
fn extract_rar(
    _archive: &Path,
    _staging_dir: &Path,
    _wanted: &std::collections::HashMap<String, ArchiveEntry>,
    _limits: &Limits,
    _total: &mut u64,
    _grand_total: u64,
    _progress: &mut Option<ExtractProgress<'_>>,
    _extracted: &mut Vec<ArchiveEntry>,
) -> Result<()> {
    Err(SummError::Unsupported("RAR archives are not supported in this build".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            z.start_file(*name, opts).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn rejects_traversal_and_extracts_safely() {
        let dir = tempfile::tempdir().unwrap();
        let zp = dir.path().join("m.zip");
        make_zip(&zp, &[
            ("Mod/fighter/mario/a.bin", b"aaaa"),
            ("../../evil.txt", b"x"),
            ("/abs/evil.txt", b"x"),
            ("__MACOSX/._junk", b"x"),
            ("setup.exe", b"MZ"),
        ]);
        let listing = inspect(&zp, &Limits::default()).unwrap();
        assert_eq!(listing.format, ArchiveFormat::Zip);
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(listing.rejected.len(), 2);
        assert_eq!(listing.executables.len(), 1);

        let staging = dir.path().join("stage");
        let tree = extract(&zp, &staging, &Limits::default(), None).unwrap();
        assert_eq!(tree.files.len(), 2);
        assert!(staging.join("Mod/fighter/mario/a.bin").is_file());
        assert!(!dir.path().join("evil.txt").exists());
        tree.cleanup();
        assert!(!staging.exists());
    }

    #[test]
    fn enforces_size_limits_during_extraction() {
        let dir = tempfile::tempdir().unwrap();
        let zp = dir.path().join("bomb.zip");
        let big = vec![0u8; 4 * 1024 * 1024];
        make_zip(&zp, &[("a.bin", &big)]);
        let limits = Limits { max_ratio: 10, ..Limits::default() };
        let err = inspect(&zp, &limits).unwrap_err();
        assert!(matches!(err, SummError::UnsafeArchive(_)), "{err}");

        let limits = Limits { max_total_bytes: 1024, ..Limits::default() };
        assert!(inspect(&zp, &limits).is_err());
    }

    #[test]
    fn directories_are_used_in_place() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("ultimate/mods/X")).unwrap();
        fs::write(dir.path().join("ultimate/mods/X/a.prc"), b"1").unwrap();
        let tree = extract(dir.path(), &dir.path().join("unused"), &Limits::default(), None).unwrap();
        assert!(!tree.owned);
        assert_eq!(tree.files.len(), 1);
        assert_eq!(tree.files[0].path.as_str(), "ultimate/mods/X/a.prc");
    }

    #[test]
    fn detects_format_by_magic() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("fake.zip");
        fs::write(&p, b"not an archive").unwrap();
        assert!(detect_format(&p).is_err());
    }
}
