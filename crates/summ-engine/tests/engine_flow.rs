//! Exercises the engine API the frontends use, without network access.

use std::io::Write;

use summ_core::model::{EmulatorInstall, StorageLocation};
use summ_core::OsKind;
use summ_engine::{AppPaths, Engine, EngineConfig};

fn zip(path: &std::path::Path, files: &[(&str, &[u8])]) {
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (n, d) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(d).unwrap();
    }
    z.finish().unwrap();
}

#[test]
fn local_install_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_roots(tmp.path().join("data"), tmp.path().join("cache"));
    let engine = Engine::new(EngineConfig { paths, os: OsKind::current() }, None).unwrap();
    assert!(engine.mods().is_err(), "no emulator yet");

    let sdmc = tmp.path().join("sdmc");
    let install = EmulatorInstall {
        id: "eden-test".into(),
        backend_id: "eden".into(),
        display_name: "Eden".into(),
        variant: None,
        version: Some("v0.2.1".into()),
        executable: None,
        data_dir: None,
        sdmc: StorageLocation::LocalPath { path: sdmc.to_string_lossy().into_owned() },
        portable: false,
        detection_source: "test".into(),
        android_package: None,
    };
    engine.set_active_emulator(install).unwrap();
    engine.set_game_version(Some("13.0.3".into())).unwrap();
    assert_eq!(engine.game_version().unwrap().version.as_deref(), Some("13.0.3"));

    let archive = tmp.path().join("Cool Mario v1.zip");
    zip(&archive, &[("Cool Mario/fighter/mario/model/body/c00/model.numatb", b"m"), ("Cool Mario/info.toml", b"i"), ("setup.exe", b"MZ")]);
    let plan = engine.plan_local(archive.to_str().unwrap(), None).unwrap();
    assert!(plan.warnings.iter().any(|w| w.contains("program")));
    let (view, _) = engine.execute_plan(&plan.plan_id, false).unwrap();
    assert!(sdmc.join("ultimate/mods/Cool Mario/info.toml").exists());
    assert!(!sdmc.join("setup.exe").exists());
    assert_eq!(view.arc_folders, vec!["Cool Mario".to_string()]);

    engine.set_mod_enabled(&view.id, false).unwrap();
    assert!(!sdmc.join("ultimate/mods/Cool Mario").exists());
    let profile = engine.create_profile("Vanilla", None, None).unwrap();
    engine.set_mod_enabled(&view.id, true).unwrap();
    let report = engine.apply_profile(&profile.id).unwrap();
    assert_eq!(report.disabled.len(), 1);
    engine.set_mod_enabled(&view.id, true).unwrap();

    let diag = engine.diagnostics();
    assert!(diag.items.iter().any(|i| i.category == "frameworks"));
    let text = engine.export_diagnostics();
    assert!(text.contains("Installed mods"));

    engine.uninstall_mod(&view.id).unwrap();
    assert!(!sdmc.join("ultimate/mods/Cool Mario").exists());
    assert!(engine.mods().unwrap().is_empty());

    // The engine restores the active emulator after a restart.
    drop(engine);
    let paths = AppPaths::from_roots(tmp.path().join("data"), tmp.path().join("cache"));
    let engine = Engine::new(EngineConfig { paths, os: OsKind::current() }, None).unwrap();
    assert_eq!(engine.active_emulator().unwrap().id, "eden-test");
}
