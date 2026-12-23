# SUMM status: verified, untested, limitations

Last updated 2026-12-22.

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
- **Release builds** (`just release`): on the same Android image, the minified x86_64 release APK starts, loads GameBanana feeds and passes the storage self-test. The packaged Windows executable starts in a real window and needs no Visual C++ runtime.
- **Desktop (Windows), Slint frontend**: builds without warnings. Every screen was reviewed in screenshots rendered by the app itself (Slint software renderer, `screenshots` feature, see `apps/desktop/src/shots.rs`), against a scratch data folder and a fake Eden folder:
  - Setup wizard: detection, choosing a folder by path, choosing the game version manually, framework recommendations.
  - Discover with live GameBanana feeds, search, preview images and the category list; a mod page with its image gallery, files, requirements, description (links and formatting) and permissions.
  - A local ZIP through plan → install → disable → verify, and the uninstall confirmation (cancelled with Esc).
  - Profiles and Downloads; Settings with its General, Emulator, Frameworks and Diagnostics tabs; the light, dark and OLED themes.
  - The sidebar has the four main pages (Discover, My Mods, Profiles, Downloads), with Settings and an emulator/game status block at the bottom. The status block opens the Emulator tab, or the Frameworks tab while ARCropolis is missing.
  - Keyboard: Ctrl+1…4 and Ctrl+5 (Settings), Ctrl+Tab, Ctrl+F, Enter to search, Tab through a page (the page scrolls to follow focus), Esc.
  - The sidebar's Launch Smash button only appears when the emulator's executable is known; the test setup had none, so it was not seen.

## Untested

- Eden itself, on Android and desktop: Eden was not installed on any test device. The real Eden DocumentsProvider and the emulator actually loading the installed mods are both unconfirmed.
- Real Android hardware (AYN Thor, other arm64 handhelds); the arm64 APK is built but has not been run.
- Linux, Steam Deck and macOS builds. On Linux, Slint and the file dialogs need system libraries (fontconfig, xkbcommon, Wayland/X11); which packages a fresh system needs has not been checked.
- The desktop app in a real window (the GPU renderer, femtovg) was not inspected; the screenshots above use Slint's software renderer. Native file dialogs (rfd), the clipboard and controller input were not exercised.
- Screen readers: Slint exposes widgets through AccessKit; no screen reader was tried.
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
- Packaging beyond the Windows ZIP and signed APK (Windows installer and code signing, AppImage, macOS bundle, AAB).
- The `tests/` integration crate is still a placeholder.
- User and developer documentation beyond this file.
