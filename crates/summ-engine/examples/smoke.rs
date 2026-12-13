//! Live, read-only check of the GameBanana and GitHub clients (no files are downloaded).
//! Usage: cargo run -p summ-engine --example smoke

use summ_core::model::{EmulatorInstall, GbFeed, SetupMode, StorageLocation};
use summ_core::OsKind;
use summ_engine::{AppPaths, Engine, EngineConfig};

fn main() {
    let tmp = std::env::temp_dir().join(format!("summ-smoke-{}", std::process::id()));
    let engine = Engine::new(EngineConfig { paths: AppPaths::from_roots(tmp.join("data"), tmp.join("cache")), os: OsKind::current() }, None).unwrap();
    for feed in [GbFeed::Featured, GbFeed::Latest, GbFeed::Popular] {
        let p = engine.gb_feed(feed, 1).unwrap();
        println!("{feed:?}: {} items (total {}), first: {:?}", p.items.len(), p.total, p.items.first().map(|i| &i.name));
    }
    let s = engine.gb_search("mario", 1).unwrap();
    println!("search 'mario': {} items of {}", s.items.len(), s.total);
    let cats = engine.gb_categories().unwrap();
    println!("categories: {} (e.g. {:?})", cats.len(), cats.iter().take(3).map(|c| &c.name).collect::<Vec<_>>());
    let id = engine.gb_feed(GbFeed::Popular, 1).unwrap().items[0].id;
    let d = engine.gb_mod(id).unwrap();
    println!(
        "mod {id} '{}': {} blocks, {} files, {} credits, requirements {:?}",
        d.summary.name,
        d.description.len(),
        d.files.len(),
        d.credits.len(),
        d.requirements.iter().map(|r| (&r.name, &r.target)).collect::<Vec<_>>()
    );
    if let Some(f) = d.files.first() {
        let list = engine.gb_file_listing(f.id).unwrap();
        println!("file {} lists {} entries", f.file_name, list.len());
    }
    let thumb = d.summary.thumbnail_url.clone().or(d.screenshots.first().cloned());
    if let Some(t) = thumb {
        println!("thumbnail cached at {}", engine.gb_image(&t).unwrap());
    }

    let sdmc = tmp.join("sdmc");
    engine
        .set_active_emulator(EmulatorInstall {
            id: "smoke".into(),
            backend_id: "eden".into(),
            display_name: "Eden".into(),
            variant: None,
            version: None,
            executable: None,
            data_dir: None,
            sdmc: StorageLocation::LocalPath { path: sdmc.to_string_lossy().into_owned() },
            portable: false,
            detection_source: "smoke".into(),
            android_package: None,
        })
        .unwrap();
    for v in ["13.0.3", "13.0.5"] {
        engine.set_game_version(Some(v.into())).unwrap();
        let r = engine.resolve_setup(SetupMode::Automatic, vec![], vec![]).unwrap();
        println!(
            "{v}: {:?} blocking={:?}",
            r.selections.iter().map(|c| format!("{} {} [{:?}]", c.framework_id, c.version, c.status)).collect::<Vec<_>>(),
            r.blocking_issues
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
