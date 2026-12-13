//! Recognizes Smash Ultimate mod packaging conventions and maps archive files onto the SD
//! card.
//!
//! Recognized structures (verified against ARCropolis and Eden documentation):
//! * whole SD card trees: `atmosphere/contents/01006A800016E000/...`, `ultimate/mods/...`
//!   (possibly under wrapper directories, e.g. `sdmc/` or `MyPack v2/`);
//! * individual ARCropolis mod folders (`<Mod>/fighter/...`, `<Mod>/ui/...`, `info.toml`);
//! * Skyline/Ozone plugins (`*.nro`, `romfs/skyline/plugins/*.nro`);
//! * ExeFS overlays (`exefs/subsdk9`, `exefs/main.npdm`) and other LayeredFS `romfs` content.
//!
//! Anything that does not match these conventions is marked for manual review.

use std::collections::BTreeMap;

use summ_archives::is_executable_name;
use summ_core::model::{LayoutEntry, LayoutTarget};
use summ_core::{SMASH_TITLE_ID_HEX, StoragePath};
use summ_emulators::ModLayout;

/// Top-level directories ARCropolis treats as game file roots inside a mod folder.
pub const ARC_ROOTS: &[&str] = &[
    "fighter", "ui", "sound", "stream;", "effect", "camera", "stage", "param", "item", "assist", "boss",
    "common", "finance", "prebuilt;", "menu", "spirits", "standard", "enemy", "render", "shader", "pokemon",
    "miihat", "maps", "fighter_c", "replay", "script",
];
/// Files ARCropolis reads at a mod folder's root.
pub const ARC_ROOT_FILES: &[&str] = &["info.toml", "config.json", "preview.webp", "preview.png", "preview.jpg", "plugin.nro"];
/// Plugins provided by the framework manager; mod archives bundling them would silently
/// downgrade or upgrade a framework.
pub const FRAMEWORK_PLUGINS: &[&str] = &["libarcropolis.nro", "libsmashline_plugin.nro"];
/// ExeFS files that make up a plugin loader (Skyline or Ozone).
pub const LOADER_FILES: &[&str] = &["subsdk9", "main.npdm"];
const DOC_EXTENSIONS: &[&str] = &["txt", "md", "pdf", "url", "html", "htm", "rtf", "doc", "docx"];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// One file's mapping from the staged tree to the SD card.
#[derive(Clone, Debug, PartialEq)]
pub struct FileMapping {
    pub source: StoragePath,
    /// SDMC-relative destination; `None` when ignored.
    pub dest: Option<StoragePath>,
    pub size: u64,
    /// Group key (see [`LayoutEntry::source`]).
    pub group: String,
}

#[derive(Clone, Debug)]
pub struct Classification {
    pub layout: Vec<LayoutEntry>,
    pub mappings: Vec<FileMapping>,
    pub warnings: Vec<String>,
    pub needs_review: bool,
}

#[derive(Clone, Debug)]
struct Placement {
    target: LayoutTarget,
    /// Source prefix whose contents map to `base`.
    root: StoragePath,
    /// Folder name under `ultimate/mods` for ArcMod placements.
    folder: Option<String>,
    confident: bool,
    note: Option<String>,
}

fn lower(c: &str) -> String {
    c.to_ascii_lowercase()
}

/// Sanitizes a display name into a mod folder name.
pub fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.()[]!&+',".contains(c) { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim().to_string();
    let t = if trimmed.is_empty() { "Mod".to_string() } else { trimmed };
    t.chars().take(96).collect()
}

fn prefix(comps: &[&str], n: usize) -> StoragePath {
    StoragePath::parse(&comps[..n].join("/")).unwrap_or_default()
}

/// Finds the placement of one file.
fn place(path: &StoragePath, fallback_folder: &str, mod_roots: &BTreeMap<String, String>) -> Placement {
    let comps: Vec<&str> = path.components().collect();
    let lc: Vec<String> = comps.iter().map(|c| lower(c)).collect();
    let n = comps.len();
    let file = lc[n - 1].as_str();

    // `atmosphere/contents/<tid>/...` anywhere in the path.
    for i in 0..n.saturating_sub(2) {
        if lc[i] == "atmosphere" && lc[i + 1] == "contents" && i + 2 < n {
            let tid = &comps[i + 2];
            if !tid.eq_ignore_ascii_case(SMASH_TITLE_ID_HEX) {
                return Placement {
                    target: LayoutTarget::Ignore,
                    root: prefix(&comps, i + 3),
                    folder: None,
                    confident: true,
                    note: Some(format!("content for another title ({tid}) is never installed")),
                };
            }
            // Sub-classify inside the Smash directory.
            let rest = &lc[i + 3..];
            if rest.len() >= 4 && rest[0] == "romfs" && rest[1] == "skyline" && rest[2] == "plugins" {
                return Placement { target: LayoutTarget::SkylinePlugin, root: prefix(&comps, i + 6), folder: None, confident: true, note: None };
            }
            if rest.first().map(String::as_str) == Some("exefs") {
                return Placement { target: LayoutTarget::ExeFs, root: prefix(&comps, i + 4), folder: None, confident: true, note: None };
            }
            if rest.first().map(String::as_str) == Some("romfs") {
                return Placement { target: LayoutTarget::RomFs, root: prefix(&comps, i + 4), folder: None, confident: true, note: None };
            }
            return Placement {
                target: LayoutTarget::SdmcRoot,
                root: prefix(&comps, i),
                folder: None,
                confident: false,
                note: Some("unusual file in the Smash LayeredFS directory".into()),
            };
        }
    }
    // `ultimate/mods/<folder>/...`
    for i in 0..n.saturating_sub(3) {
        if lc[i] == "ultimate" && lc[i + 1] == "mods" {
            return Placement {
                target: LayoutTarget::ArcMod,
                root: prefix(&comps, i + 3),
                folder: Some(comps[i + 2].to_string()),
                confident: true,
                note: None,
            };
        }
    }
    // `contents/<tid>/...` without the `atmosphere` parent.
    for i in 0..n.saturating_sub(2) {
        if lc[i] == "contents" && comps[i + 1].eq_ignore_ascii_case(SMASH_TITLE_ID_HEX) {
            let rest = &lc[i + 2..];
            if rest.len() >= 4 && rest[0] == "romfs" && rest[1] == "skyline" && rest[2] == "plugins" {
                return Placement { target: LayoutTarget::SkylinePlugin, root: prefix(&comps, i + 5), folder: None, confident: true, note: None };
            }
            if rest.first().map(String::as_str) == Some("exefs") {
                return Placement { target: LayoutTarget::ExeFs, root: prefix(&comps, i + 3), folder: None, confident: true, note: None };
            }
            if rest.first().map(String::as_str) == Some("romfs") {
                return Placement { target: LayoutTarget::RomFs, root: prefix(&comps, i + 3), folder: None, confident: true, note: None };
            }
        }
    }
    // `romfs/skyline/plugins/x.nro` or `skyline/plugins/x.nro`.
    for i in 0..n.saturating_sub(2) {
        if lc[i] == "skyline" && lc[i + 1] == "plugins" {
            return Placement { target: LayoutTarget::SkylinePlugin, root: prefix(&comps, i + 2), folder: None, confident: true, note: None };
        }
    }
    // `exefs/...`
    for i in 0..n.saturating_sub(1) {
        if lc[i] == "exefs" {
            return Placement { target: LayoutTarget::ExeFs, root: prefix(&comps, i + 1), folder: None, confident: true, note: None };
        }
    }
    // A mod folder containing ARC roots (`<Mod>/fighter/...`).
    for i in 0..n.saturating_sub(1) {
        if ARC_ROOTS.contains(&lc[i].as_str()) {
            let (root, folder) = if i == 0 {
                (StoragePath::root(), fallback_folder.to_string())
            } else {
                (prefix(&comps, i), comps[i - 1].to_string())
            };
            return Placement { target: LayoutTarget::ArcMod, root, folder: Some(folder), confident: true, note: None };
        }
    }
    // Files directly inside a detected mod root (info.toml, preview, config.json).
    let dir = path.parent().unwrap_or_default();
    if let Some(folder) = mod_roots.get(dir.as_str()) {
        return Placement { target: LayoutTarget::ArcMod, root: dir, folder: Some(folder.clone()), confident: true, note: None };
    }
    // Loose plugins.
    if file.ends_with(".nro") {
        return Placement { target: LayoutTarget::SkylinePlugin, root: dir, folder: None, confident: n == 1, note: None };
    }
    let ext = path.extension().unwrap_or_default();
    if DOC_EXTENSIONS.contains(&ext.as_str()) || IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return Placement { target: LayoutTarget::Ignore, root: path.clone(), folder: None, confident: true, note: Some("documentation or preview image".into()) };
    }
    Placement {
        target: LayoutTarget::Ignore,
        root: if n > 1 { prefix(&comps, 1) } else { path.clone() },
        folder: None,
        confident: false,
        note: Some("not recognized as a Smash mod file; choose a destination if it is needed".into()),
    }
}

/// Destination base directory for a target.
pub fn target_base(layout: &ModLayout, target: LayoutTarget, folder: &str) -> Option<StoragePath> {
    match target {
        LayoutTarget::ArcMod => layout.arc_mods_dir.join(folder).ok(),
        LayoutTarget::SkylinePlugin => Some(layout.plugins_dir.clone()),
        LayoutTarget::ExeFs => Some(layout.exefs_dir.clone()),
        LayoutTarget::RomFs => Some(layout.romfs_dir.clone()),
        LayoutTarget::SdmcRoot => Some(StoragePath::root()),
        LayoutTarget::Ignore => None,
    }
}

/// Normalizes the Smash title ID directory to upper case (Eden builds the path with
/// `{:016X}`; Linux filesystems are case-sensitive).
fn normalize_title_dir(p: StoragePath) -> StoragePath {
    let comps: Vec<String> = p.components().map(str::to_string).collect();
    let mut out = comps.clone();
    for i in 0..comps.len().saturating_sub(2) {
        if comps[i].eq_ignore_ascii_case("atmosphere") && comps[i + 1].eq_ignore_ascii_case("contents") && comps[i + 2].eq_ignore_ascii_case(SMASH_TITLE_ID_HEX) {
            out[i] = "atmosphere".into();
            out[i + 1] = "contents".into();
            out[i + 2] = SMASH_TITLE_ID_HEX.into();
        }
    }
    StoragePath::parse(&out.join("/")).unwrap_or(p)
}

/// Options influencing default classification.
#[derive(Clone, Debug)]
pub struct ClassifyOptions {
    /// Folder name used when an archive contains a bare mod (`fighter/...` at its root).
    pub fallback_folder: String,
    /// Skip bundled Skyline/Ozone ExeFS files (ARCropolis issue #157).
    pub skip_bundled_loaders: bool,
}

/// Classifies files and computes destinations. `overrides` (from the layout editor)
/// replace the target and destination of matching groups.
pub fn classify(files: &[(StoragePath, u64)], layout: &ModLayout, opts: &ClassifyOptions, overrides: Option<&[LayoutEntry]>) -> Classification {
    // First pass: mod roots implied by ARC roots, so `info.toml` next to `fighter/` is
    // recognized.
    let mut mod_roots: BTreeMap<String, String> = BTreeMap::new();
    for (p, _) in files {
        let comps: Vec<&str> = p.components().collect();
        for i in 0..comps.len().saturating_sub(1) {
            if ARC_ROOTS.contains(&lower(comps[i]).as_str()) {
                let (root, folder) = if i == 0 {
                    (String::new(), opts.fallback_folder.clone())
                } else {
                    (comps[..i].join("/"), comps[i - 1].to_string())
                };
                mod_roots.entry(root).or_insert(folder);
                break;
            }
        }
    }

    let mut groups: BTreeMap<String, LayoutEntry> = BTreeMap::new();
    let mut placements: Vec<(StoragePath, u64, Placement, String)> = Vec::new();
    let mut warnings = Vec::new();
    let mut bundled_loader = false;
    let mut bundled_framework = Vec::new();
    let mut executables = Vec::new();

    for (path, size) in files {
        let mut pl = place(path, &opts.fallback_folder, &mod_roots);
        let name = lower(path.file_name().unwrap_or_default());
        if is_executable_name(path) {
            executables.push(path.to_string());
            pl = Placement { target: LayoutTarget::Ignore, root: path.clone(), folder: None, confident: true, note: Some("programs and installers are never installed or run".into()) };
        } else if pl.target == LayoutTarget::ExeFs && LOADER_FILES.contains(&name.as_str()) && opts.skip_bundled_loaders {
            bundled_loader = true;
            pl = Placement {
                target: LayoutTarget::Ignore,
                root: pl.root.clone(),
                folder: None,
                confident: true,
                note: Some("bundled plugin loader skipped; manage Skyline/Ozone in Frameworks".into()),
            };
        } else if pl.target == LayoutTarget::SkylinePlugin && FRAMEWORK_PLUGINS.contains(&name.as_str()) {
            bundled_framework.push(name.clone());
            pl = Placement {
                target: LayoutTarget::Ignore,
                root: path.clone(),
                folder: None,
                confident: true,
                note: Some("framework plugin skipped; manage it in Frameworks".into()),
            };
        }
        let key = format!("{:?}:{}", pl.target, pl.root);
        let entry = groups.entry(key.clone()).or_insert_with(|| LayoutEntry {
            source: key.clone(),
            target: pl.target,
            destination: pl.folder.clone().unwrap_or_default(),
            file_count: 0,
            bytes: 0,
            confident: pl.confident,
            note: pl.note.clone(),
        });
        entry.file_count += 1;
        entry.bytes += size;
        entry.confident &= pl.confident;
        placements.push((path.clone(), *size, pl, key));
    }

    // Apply layout editor overrides.
    if let Some(ovr) = overrides {
        for o in ovr {
            if let Some(g) = groups.get_mut(&o.source) {
                g.target = o.target;
                g.destination = o.destination.clone();
                g.confident = true;
            }
        }
    }

    let mut mappings = Vec::with_capacity(placements.len());
    for (path, size, pl, key) in placements {
        let g = &groups[&key];
        let rel = path.strip_prefix(&pl.root).unwrap_or_else(|| StoragePath::parse(path.file_name().unwrap_or("file")).unwrap_or_default());
        let rel = if rel.is_root() { StoragePath::parse(path.file_name().unwrap_or("file")).unwrap_or_default() } else { rel };
        let folder = if g.destination.is_empty() { folder_name(&opts.fallback_folder) } else { folder_name(&g.destination) };
        let dest = target_base(layout, g.target, &folder).map(|base| {
            if g.target == LayoutTarget::SdmcRoot { normalize_title_dir(rel.clone()) } else { base.join_path(&rel) }
        });
        mappings.push(FileMapping { source: path, dest, size, group: key });
    }

    if bundled_loader {
        warnings.push(
            "This archive bundles plugin loader files (exefs/subsdk9, main.npdm). They were skipped because bundled copies are often outdated and would replace your Skyline/Ozone installation (see ARCropolis issue #157).".into(),
        );
    }
    if !bundled_framework.is_empty() {
        warnings.push(format!("This archive bundles framework plugins ({}); they were skipped. Install frameworks from the Frameworks page.", bundled_framework.join(", ")));
    }
    if !executables.is_empty() {
        warnings.push(format!("Ignored {} program/installer file(s): {}. SUMM never runs files from mod archives.", executables.len(), executables.join(", ")));
    }
    let layout_entries: Vec<LayoutEntry> = groups.into_values().collect();
    let needs_review = layout_entries.iter().any(|g| !g.confident) || !mappings.iter().any(|m| m.dest.is_some());
    if !mappings.iter().any(|m| m.dest.is_some()) {
        warnings.push("No installable Smash mod files were recognized in this archive.".into());
    }
    Classification { layout: layout_entries, mappings, warnings, needs_review }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[&str]) -> Vec<(StoragePath, u64)> {
        list.iter().map(|p| (StoragePath::parse(p).unwrap(), 10)).collect()
    }

    fn opts() -> ClassifyOptions {
        ClassifyOptions { fallback_folder: "Fallback Mod".into(), skip_bundled_loaders: true }
    }

    fn dests(c: &Classification) -> Vec<String> {
        let mut v: Vec<String> = c.mappings.iter().filter_map(|m| m.dest.as_ref().map(|d| d.to_string())).collect();
        v.sort();
        v
    }

    #[test]
    fn full_sdmc_tree_under_wrapper() {
        let c = classify(
            &files(&[
                "MyPack v2/sdmc/atmosphere/contents/01006a800016e000/romfs/skyline/plugins/libplugin.nro",
                "MyPack v2/sdmc/ultimate/mods/Cool Mario/fighter/mario/model/body/c00/model.numatb",
                "MyPack v2/sdmc/ultimate/mods/Cool Mario/info.toml",
                "MyPack v2/readme.txt",
            ]),
            &ModLayout::standard(),
            &opts(),
            None,
        );
        assert_eq!(
            dests(&c),
            vec![
                "atmosphere/contents/01006A800016E000/romfs/skyline/plugins/libplugin.nro".to_string(),
                "ultimate/mods/Cool Mario/fighter/mario/model/body/c00/model.numatb".to_string(),
                "ultimate/mods/Cool Mario/info.toml".to_string(),
            ]
        );
        assert!(!c.needs_review);
    }

    #[test]
    fn bare_mod_folder_and_loose_assets() {
        let c = classify(&files(&["Cool Mario/fighter/mario/a.nutexb", "Cool Mario/info.toml", "Cool Mario/preview.webp"]), &ModLayout::standard(), &opts(), None);
        assert!(dests(&c).iter().all(|d| d.starts_with("ultimate/mods/Cool Mario/")));
        assert_eq!(dests(&c).len(), 3);

        let c = classify(&files(&["fighter/mario/a.nutexb", "ui/x.bntx"]), &ModLayout::standard(), &opts(), None);
        assert_eq!(dests(&c), vec!["ultimate/mods/Fallback Mod/fighter/mario/a.nutexb", "ultimate/mods/Fallback Mod/ui/x.bntx"]);
    }

    #[test]
    fn skips_bundled_loaders_frameworks_and_executables() {
        let c = classify(
            &files(&[
                "atmosphere/contents/01006A800016E000/exefs/subsdk9",
                "atmosphere/contents/01006A800016E000/exefs/main.npdm",
                "atmosphere/contents/01006A800016E000/romfs/skyline/plugins/libarcropolis.nro",
                "atmosphere/contents/01006A800016E000/romfs/skyline/plugins/libhdr.nro",
                "Installer.exe",
            ]),
            &ModLayout::standard(),
            &opts(),
            None,
        );
        assert_eq!(dests(&c), vec!["atmosphere/contents/01006A800016E000/romfs/skyline/plugins/libhdr.nro"]);
        assert_eq!(c.warnings.len(), 3);
    }

    #[test]
    fn unknown_content_needs_review_and_overrides_apply() {
        let c = classify(&files(&["weird/data.bin"]), &ModLayout::standard(), &opts(), None);
        assert!(c.needs_review);
        let mut layout = c.layout.clone();
        layout[0].target = LayoutTarget::ArcMod;
        layout[0].destination = "Weird".into();
        let c2 = classify(&files(&["weird/data.bin"]), &ModLayout::standard(), &opts(), Some(&layout));
        assert_eq!(dests(&c2), vec!["ultimate/mods/Weird/data.bin"]);
        assert!(!c2.needs_review);
    }

    #[test]
    fn ignores_other_titles() {
        let c = classify(&files(&["atmosphere/contents/0100000000010000/romfs/x"]), &ModLayout::standard(), &opts(), None);
        assert!(dests(&c).is_empty());
    }
}
