# SUMM status: verified, untested, limitations

Last updated 2026-12-13.

## Verified

- **Shared Rust backend**: `cargo test --workspace` passes. The tests cover:
  - storage and the archive installer;
  - transactions, crash recovery and rollback;
  - conflicts, overwrite confirmation and restore;
  - updates, disable/enable, profiles, ARCropolis presets;
  - keeping user-changed files on uninstall;
  - GameBanana/GitHub parsing, downloads, framework resolution and diagnostics sanitizing.
- **SAF storage layer** (`summ-ffi`): tests run the full `Storage` contract and an install → disable → enable → uninstall lifecycle against a fake provider. The fake copies the quirks of Eden's DocumentsProvider, read from Eden's source: " (1)" suffixes, rename overwrites silently, directory moves fail, delete only removes empty folders.
- **Android app, debug APK on an Android 15 x86_64 emulator image (API 35)**:
  - Discover loads GameBanana feeds and categories; mod pages render.
  - The storage self-test passes against Android's own external-storage DocumentsProvider.
  - Setup accepted a granted folder that has an `sdmc` subfolder.
  - A local ZIP went through the full cycle in that folder via SAF: plan, install, disable, enable, verify (detected a changed file), uninstall (kept the changed file in `.summ/kept`).
  - The OLED theme works, and gamepad keys work: D-pad focus, A, L1/R1.
- **Desktop (Windows)**: builds and starts cleanly (log checked). The UI has not been reviewed visually.

## Untested

- Eden itself, on Android and desktop: Eden was not installed on any test device. The real Eden DocumentsProvider and the emulator actually loading the installed mods are both unconfirmed.
- Real Android hardware (AYN Thor, other arm64 handhelds); the arm64 APK is built but has not been run.
- Linux, Steam Deck and macOS builds.
- Installing frameworks (Skyline/ARCropolis/Ozone/Smashline): this would download release archives, so it was not run during development. Resolution and checksum logic are unit-tested only.
- Downloading mods from GameBanana end to end.

## Known limitations

- **RAR on Android**: `unrar`'s build script cannot cross-compile from a Windows host, so Android builds made on Windows have no RAR support. ZIP and 7z work. A Linux build host may be able to enable the `rar` feature (untested).
- **No "verified" compatibility entries yet**: nothing has been confirmed in an emulator, so frameworks are marked experimental or reported working, with evidence links.
- **No default remote manifest URL**: the bundled manifests are used until the user sets one.
- **Free space on SAF** is unknown; providers do not report it.
- **Folder moves through Eden's provider** use copy + delete, which is slower for large mods.
- **Unmanaged Skyline/Ozone detection** is heuristic.
- **Game version on Android** must be selected manually, because Eden does not expose the installed update version.

## Not done yet

- CI workflows (desktop on Windows/Linux/macOS, Android).
- Packaging (Windows installer, AppImage, macOS bundle, signed APK/AAB).
- The `tests/` integration crate is still a placeholder.
- User and developer documentation beyond this file.
