# SUMM task runner. Run `just` to list recipes.
#
# Android recipes need the Android SDK/NDK (ANDROID_HOME, ANDROID_NDK_HOME), cargo-ndk
# (`cargo install cargo-ndk`) and a Rust target per ABI (`rustup target add aarch64-linux-android`).

set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

gradlew := if os_family() == "windows" { ".\\gradlew.bat" } else { "./gradlew" }

# List recipes
default:
    @just --list

# Type-check the whole workspace
check:
    cargo check --workspace --all-targets

# Run all Rust tests
test:
    cargo test --workspace

# Run one crate's tests, e.g. `just test-crate summ-installer`
test-crate crate:
    cargo test -p {{crate}}

# Lint with clippy
clippy:
    cargo clippy --workspace --all-targets

# Format all Rust code
fmt:
    cargo fmt --all

# Check formatting without changing files
fmt-check:
    cargo fmt --all -- --check

# Run the desktop app (debug)
desktop:
    cargo run -p summ-desktop

# Run the desktop app with its data in a separate folder, e.g. `just desktop-with target/dev-data`
desktop-with dir:
    cargo run -p summ-desktop --config "env.SUMM_DATA_DIR='{{dir}}'"

# Render desktop screenshots headlessly from a script (commands are listed in apps/desktop/src/shots.rs),
# e.g. `just desktop-shots shots.txt target/shots target/dev-data`
desktop-shots script out dir:
    cargo run -p summ-desktop --features screenshots --config "env.SUMM_SHOTS='{{script}}'" --config "env.SUMM_SHOTS_OUT='{{out}}'" --config "env.SUMM_DATA_DIR='{{dir}}'"

# Build the desktop app (release)
desktop-release:
    cargo build -p summ-desktop --release

# Build the Android debug APK, e.g. `just android arm64-v8a,x86_64`
[working-directory: 'apps/android']
android abis="arm64-v8a":
    {{gradlew}} assembleDebug "-Psumm.abis={{abis}}"

# Rebuild the Android APK without recompiling Rust (Kotlin/resource changes only)
[working-directory: 'apps/android']
android-ui abis="arm64-v8a":
    {{gradlew}} assembleDebug "-Psumm.abis={{abis}}" "-Psumm.skipRust=true"

# Build the Android release APK (unsigned unless signing is configured)
[working-directory: 'apps/android']
android-release abis="arm64-v8a":
    {{gradlew}} assembleRelease "-Psumm.abis={{abis}}"

# Build the release files (Windows ZIP, signed APK, checksums) into dist/
release:
    powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File scripts/release.ps1

# Build and install the debug APK on the connected device or emulator
[working-directory: 'apps/android']
android-install abis="arm64-v8a":
    {{gradlew}} installDebug "-Psumm.abis={{abis}}"

# Regenerate the Kotlin bindings from the built Android library
[working-directory: 'apps/android']
bindings abis="arm64-v8a":
    {{gradlew}} :app:generateBindings "-Psumm.abis={{abis}}"

# Remove Rust and Android build outputs
clean:
    cargo clean
    just android-clean

[working-directory: 'apps/android']
[private]
android-clean:
    {{gradlew}} clean
