//! End-to-end installer behavior against in-memory storage.

use std::collections::BTreeMap;
use std::io::Read;

use summ_core::StoragePath;
use summ_core::model::{ConflictKind, PlanAction};
use summ_core::{Result, SummError};
use summ_database::Database;
use summ_emulators::ModLayout;
use summ_installer::{InstallContext, InstallRequest, SourceTree, execute_install, library, plan_install, recover};
use summ_storage::{MemoryStorage, Storage, ops};

struct MapTree(BTreeMap<String, Vec<u8>>);

impl MapTree {
    fn new(files: &[(&str, &str)]) -> Self {
        MapTree(files.iter().map(|(p, c)| (p.to_string(), c.as_bytes().to_vec())).collect())
    }
    fn listing(&self) -> Vec<(StoragePath, u64)> {
        self.0.iter().map(|(p, c)| (StoragePath::parse(p).unwrap(), c.len() as u64)).collect()
    }
}

impl SourceTree for MapTree {
    fn open(&self, path: &StoragePath) -> Result<Box<dyn Read + Send>> {
        let data = self.0.get(path.as_str()).ok_or_else(|| SummError::NotFound(path.to_string()))?.clone();
        Ok(Box::new(std::io::Cursor::new(data)))
    }
}

fn p(s: &str) -> StoragePath {
    StoragePath::parse(s).unwrap()
}

fn read(s: &dyn Storage, path: &str) -> String {
    ops::read_to_string(s, &p(path), 1 << 20).unwrap()
}

fn install(ctx: InstallContext<'_>, name: &str, tree: &MapTree, confirm: bool) -> Result<String> {
    let plan = plan_install(ctx, &tree.listing(), InstallRequest::local(name))?;
    Ok(execute_install(ctx, &plan, tree, confirm, None)?.mod_id)
}

fn arc_config(s: &MemoryStorage) {
    let dir = "ultimate/arcropolis/config/1/2";
    ops::write_bytes(s, &p(&format!("{dir}/version")), b"4.1.4").unwrap();
    ops::write_bytes(s, &p(&format!("{dir}/workspace")), b"Default").unwrap();
    ops::write_bytes(s, &p(&format!("{dir}/workspace_list")), br#"{"Default":"presets"}"#).unwrap();
    ops::write_bytes(s, &p(&format!("{dir}/presets")), b"[]").unwrap();
}

#[test]
fn install_disable_enable_uninstall() {
    let s = MemoryStorage::new();
    let db = Database::open_in_memory().unwrap();
    let layout = ModLayout::standard();
    let ctx = InstallContext { storage: &s, db: &db, emulator_id: "emu", layout: &layout };
    arc_config(&s);
    ops::write_bytes(&s, &p("ultimate/mods/Manual/fighter/x.bin"), b"manual").unwrap();
    let pristine_manual = read(&s, "ultimate/mods/Manual/fighter/x.bin");

    let tree = MapTree::new(&[
        ("Cool Mario/fighter/mario/model/body/c00/model.numatb", "mario"),
        ("Cool Mario/info.toml", "info"),
        ("readme.txt", "docs"),
    ]);
    let id = install(ctx, "Cool Mario", &tree, false).unwrap();
    assert_eq!(read(&s, "ultimate/mods/Cool Mario/fighter/mario/model/body/c00/model.numatb"), "mario");
    assert!(!ops::exists(&s, &p("readme.txt")).unwrap());
    let presets = read(&s, "ultimate/arcropolis/config/1/2/presets");
    assert!(presets.contains(&summ_core::hash40::arcropolis_mod_hash("Cool Mario").to_string()));

    // Disable moves the whole folder into the stash; enable brings it back.
    library::set_enabled(ctx, &id, false).unwrap();
    assert!(!ops::exists(&s, &p("ultimate/mods/Cool Mario")).unwrap());
    let files = library::mod_files(ctx, &id, true).unwrap();
    assert!(files.iter().all(|f| f.state == summ_core::model::FileState::Stashed));
    library::set_enabled(ctx, &id, true).unwrap();
    assert_eq!(read(&s, "ultimate/mods/Cool Mario/info.toml"), "info");
    assert!(library::mod_files(ctx, &id, true).unwrap().iter().all(|f| f.state == summ_core::model::FileState::Ok));

    // Unmanaged content is reported and adoptable.
    let unmanaged = library::scan_unmanaged(ctx).unwrap();
    assert_eq!(unmanaged.len(), 1);
    assert_eq!(unmanaged[0].path, "ultimate/mods/Manual");

    library::uninstall(ctx, &id).unwrap();
    assert!(!ops::exists(&s, &p("ultimate/mods/Cool Mario")).unwrap());
    assert!(ops::exists(&s, &p("ultimate/mods")).unwrap());
    assert_eq!(read(&s, "ultimate/mods/Manual/fighter/x.bin"), pristine_manual);
    assert!(db.list_mods("emu").unwrap().is_empty());
    assert!(!ops::exists(&s, &p(".summ")).unwrap());
}

#[test]
fn overwrites_need_confirmation_and_are_restored() {
    let s = MemoryStorage::new();
    let db = Database::open_in_memory().unwrap();
    let layout = ModLayout::standard();
    let ctx = InstallContext { storage: &s, db: &db, emulator_id: "emu", layout: &layout };
    let plugins = "atmosphere/contents/01006A800016E000/romfs/skyline/plugins";
    ops::write_bytes(&s, &p(&format!("{plugins}/libmanual.nro")), b"manual").unwrap();

    let a = install(ctx, "A", &MapTree::new(&[("libshared.nro", "from A")]), false).unwrap();
    // B replaces A's plugin and an unmanaged plugin: requires confirmation.
    let tree_b = MapTree::new(&[("libshared.nro", "from B"), ("libmanual.nro", "B manual")]);
    let plan = plan_install(ctx, &tree_b.listing(), InstallRequest::local("B")).unwrap();
    assert!(plan.view.requires_confirmation);
    assert!(plan.view.conflicts.iter().any(|c| c.kind == ConflictKind::Unmanaged));
    assert!(plan.view.conflicts.iter().any(|c| c.kind == ConflictKind::SameFile));
    assert!(execute_install(ctx, &plan, &tree_b, false, None).is_err());
    assert_eq!(read(&s, &format!("{plugins}/libshared.nro")), "from A");

    let b = execute_install(ctx, &plan, &tree_b, true, None).unwrap().mod_id;
    assert_eq!(read(&s, &format!("{plugins}/libshared.nro")), "from B");
    // The unmanaged file was preserved, not deleted.
    let replaced: Vec<_> = ops::walk_files(&s, &p(".summ/replaced")).unwrap();
    assert_eq!(replaced.len(), 1);
    assert_eq!(ops::read_to_string(&s, &replaced[0].0, 100).unwrap(), "manual");

    // Uninstalling B restores A's file and ownership.
    library::uninstall(ctx, &b).unwrap();
    assert_eq!(read(&s, &format!("{plugins}/libshared.nro")), "from A");
    assert_eq!(db.owner_of("emu", &format!("{plugins}/libshared.nro")).unwrap().unwrap().owner_id, a);
}

#[test]
fn update_removes_dropped_files_and_cancel_rolls_back() {
    let s = MemoryStorage::new();
    let db = Database::open_in_memory().unwrap();
    let layout = ModLayout::standard();
    let ctx = InstallContext { storage: &s, db: &db, emulator_id: "emu", layout: &layout };
    let v1 = MapTree::new(&[("M/fighter/a.bin", "a1"), ("M/fighter/b.bin", "b1")]);
    let id = install(ctx, "M", &v1, false).unwrap();

    let v2 = MapTree::new(&[("M/fighter/a.bin", "a2"), ("M/fighter/c.bin", "c2")]);
    let mut req = InstallRequest::local("M");
    req.existing_mod_id = Some(id.clone());
    let plan = plan_install(ctx, &v2.listing(), req.clone()).unwrap();
    assert!(!plan.view.requires_confirmation);
    assert_eq!(plan.items.iter().filter(|i| i.action == PlanAction::Remove).count(), 1);

    // Cancelling midway leaves version 1 intact.
    let before = s.files();
    let mut calls = 0;
    let mut cancel = |_: u64, _: u64| {
        calls += 1;
        calls < 2
    };
    let r = execute_install(ctx, &plan, &v2, false, Some(&mut cancel));
    assert!(matches!(r, Err(SummError::Cancelled)));
    assert_eq!(s.files(), before);
    assert!(recover(ctx).unwrap().is_empty());

    execute_install(ctx, &plan, &v2, false, None).unwrap();
    assert_eq!(read(&s, "ultimate/mods/M/fighter/a.bin"), "a2");
    assert!(!ops::exists(&s, &p("ultimate/mods/M/fighter/b.bin")).unwrap());
    assert_eq!(db.files_of(summ_database::OwnerType::Mod, &id).unwrap().len(), 2);
}

#[test]
fn updating_a_disabled_mod_changes_nothing_until_installed() {
    let s = MemoryStorage::new();
    let db = Database::open_in_memory().unwrap();
    let layout = ModLayout::standard();
    let ctx = InstallContext { storage: &s, db: &db, emulator_id: "emu", layout: &layout };
    let v1 = MapTree::new(&[("M/fighter/a.bin", "a1"), ("M/fighter/b.bin", "b1"), ("M/fighter/d.bin", "d1")]);
    let id = install(ctx, "M", &v1, false).unwrap();
    library::set_enabled(ctx, &id, false).unwrap();
    // Files the user put at the disabled mod's paths: one the update writes, one it drops.
    ops::write_bytes(&s, &p("ultimate/mods/M/fighter/a.bin"), b"user a").unwrap();
    ops::write_bytes(&s, &p("ultimate/mods/M/fighter/b.bin"), b"user b").unwrap();
    let before = s.files();

    let v2 = MapTree::new(&[("M/fighter/a.bin", "a2"), ("M/fighter/c.bin", "c2")]);
    let mut req = InstallRequest::local("M");
    req.existing_mod_id = Some(id.clone());
    let plan = plan_install(ctx, &v2.listing(), req).unwrap();
    assert!(plan.view.warnings.iter().any(|w| w.contains("will enable it")));
    assert!(plan.view.requires_confirmation);
    assert_eq!(s.files(), before);
    assert!(!db.get_mod(&id).unwrap().unwrap().enabled);

    // A cancelled install leaves it disabled with its stash intact.
    let mut cancel = |_: u64, _: u64| false;
    assert!(execute_install(ctx, &plan, &v2, true, Some(&mut cancel)).is_err());
    assert_eq!(s.files(), before);
    assert!(!db.get_mod(&id).unwrap().unwrap().enabled);

    execute_install(ctx, &plan, &v2, true, None).unwrap();
    assert!(db.get_mod(&id).unwrap().unwrap().enabled);
    assert_eq!(read(&s, "ultimate/mods/M/fighter/a.bin"), "a2");
    assert_eq!(read(&s, "ultimate/mods/M/fighter/c.bin"), "c2");
    assert_eq!(read(&s, "ultimate/mods/M/fighter/b.bin"), "user b");
    assert!(s.files().iter().any(|(k, v)| k.starts_with(".summ/replaced/") && v == b"user a"));
    assert!(!ops::exists(&s, &p(summ_core::SUMM_STASH_DIR)).unwrap());
    assert!(library::mod_files(ctx, &id, true).unwrap().iter().all(|f| f.state == summ_core::model::FileState::Ok));
}

#[test]
fn arc_asset_conflicts_are_reported() {
    let s = MemoryStorage::new();
    let db = Database::open_in_memory().unwrap();
    let layout = ModLayout::standard();
    let ctx = InstallContext { storage: &s, db: &db, emulator_id: "emu", layout: &layout };
    install(ctx, "One", &MapTree::new(&[("One/fighter/mario/x.nutexb", "1")]), false).unwrap();
    let tree = MapTree::new(&[("Two/fighter/mario/x.nutexb", "2")]);
    let plan = plan_install(ctx, &tree.listing(), InstallRequest::local("Two")).unwrap();
    assert!(plan.view.conflicts.iter().any(|c| c.kind == ConflictKind::ArcAsset));
    assert!(!plan.view.requires_confirmation);
    execute_install(ctx, &plan, &tree, false, None).unwrap();
    let all = library::conflicts(ctx).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].mods.len(), 2);
}

#[test]
fn uninstall_keeps_files_changed_after_install() {
    let s = MemoryStorage::new();
    let db = Database::open_in_memory().unwrap();
    let layout = ModLayout::standard();
    let ctx = InstallContext { storage: &s, db: &db, emulator_id: "emu", layout: &layout };
    let tree = MapTree::new(&[("Edited/fighter/a.bin", "aaaa"), ("Edited/fighter/b.bin", "bbbb")]);
    let id = install(ctx, "Edited", &tree, false).unwrap();
    // Same size, different content: only a hash comparison catches it.
    ops::write_bytes(&s, &p("ultimate/mods/Edited/fighter/b.bin"), b"BBBB").unwrap();

    let warnings = library::uninstall(ctx, &id).unwrap();
    assert!(!ops::exists(&s, &p("ultimate/mods/Edited")).unwrap());
    let kept = format!(".summ/kept/Edited-{}/ultimate/mods/Edited/fighter/b.bin", &id[..8]);
    assert_eq!(read(&s, &kept), "BBBB");
    assert!(!ops::exists(&s, &p(&format!(".summ/kept/Edited-{}/ultimate/mods/Edited/fighter/a.bin", &id[..8]))).unwrap());
    assert!(warnings.iter().any(|w| w.contains("1 file(s) had been changed")), "{warnings:?}");
}
