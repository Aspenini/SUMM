//! Prints the Eden installations detected on this machine.
use summ_compatibility::ManifestSet;
use summ_emulators::EmulatorRegistry;
use summ_platform::HostEnv;

fn main() {
    let manifests = ManifestSet::bundled().expect("bundled manifests");
    let registry = EmulatorRegistry::with_builtin(&manifests);
    let env = HostEnv::capture();
    for install in registry.discover_all(&env) {
        let backend = registry.get(&install.backend_id).unwrap();
        println!("{install:#?}");
        println!("game version: {:#?}", backend.detect_game_version(&install, None));
        println!("notes: {:#?}", backend.notes(&install));
    }
}
