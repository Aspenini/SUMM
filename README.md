# SUMM: Smash Ultimate Mod Manager

SUMM finds, installs and manages Super Smash Bros. Ultimate mods for the [Eden](https://eden-emu.dev) emulator, on Windows and Android.

**[Download the latest version](https://github.com/Aspenini/SUMM/releases)**

> [!WARNING]
> SUMM is an early version. Its automated tests pass, but installing mods into a real copy of Eden and loading them in the game has not been confirmed yet. Back up your Eden data and saves before you use it.

## Features

- **Find mods:** browse and search GameBanana, and download mods inside the app.
- **Install from a file:** ZIP and 7z archives work everywhere; RAR works on Windows only.
- **See changes first:** SUMM lists the files a mod will add or replace before it installs anything.
- **Undo:** uninstalling a mod restores the files it replaced. Files you changed yourself are kept.
- **Turn mods on and off** without reinstalling them, and save sets of mods as profiles.
- **Set up frameworks:** SUMM picks versions of ARCropolis and Skyline or Ozone for your game version, and checks each download against a known checksum.
- **Spot problems:** find mods that conflict, check installed files and look for mod updates.

SUMM writes only to Eden's virtual SD card and its own folders. It does not touch your saves, keys or firmware.

## What you need

- Eden, already set up and able to run the game. Start the game once before you use SUMM.
- Your own legally dumped copy of Super Smash Bros. Ultimate. SUMM does not provide game files, firmware or keys.
- 64-bit Windows, or a 64-bit ARM device with Android 8 or newer.

## Install

### Windows

1. Download `SUMM-<version>-windows-x86_64.zip` and extract it.
2. Run `SUMM.exe`.

The app is not code-signed, so Windows SmartScreen may warn you. If you trust the download, choose **More info**, then **Run anyway**.

SUMM keeps its data in your user profile. To keep it next to the app instead, create a folder named `summ-data` beside `SUMM.exe` before you start it.

### Android

1. Download `SUMM-<version>-android-arm64.apk` on your device and open it.
2. Allow installs from this source if Android asks.

No root is needed.

## Get started

1. Close Eden, then open SUMM and follow the setup.
   - **Windows:** SUMM looks for Eden by itself. If it isn't found, choose Eden's data folder.
   - **Android:** when the folder picker opens, choose **Eden** in its side menu, then **Use this folder**.
2. Check the game version. On Android you have to choose it yourself.
3. Install the recommended frameworks. Mods don't load without them.
4. Start the game and look for the ARCropolis version on the title screen.
5. Close the game, then install a mod from **Discover** or from a file.

On Android, run **More → Storage test → Eden data folder** first. If any line says `FAIL`, stop and report it.

## Known limitations

- RAR mods can't be installed on Android.
- Large mods can be slow to turn on or off on Android, because Eden's folders have to be copied instead of moved.
- Linux and macOS builds have not been tested, so there are no downloads for them.

## Report a problem

[Open an issue](https://github.com/Aspenini/SUMM/issues) with your device, your Eden version, the mod and what happened. The **Diagnostics** page can export a report to attach. It removes your user name, keys and email addresses, but read it before you post it.

## Build from source

You need [Rust](https://rustup.rs) 1.95 or newer and [just](https://github.com/casey/just).

| Command | What it does |
| --- | --- |
| `just desktop` | Runs the desktop app |
| `just test` | Runs the tests |
| `just android` | Builds a debug APK |
| `just release` | Builds the release files into `dist/` (Windows only) |

Android builds also need the Android SDK and NDK, a JDK (17 or newer), [cargo-ndk](https://github.com/bbqsrc/cargo-ndk) and the `aarch64-linux-android` Rust target. Release APKs need a signing key: copy `apps/android/keystore.properties.example` to `keystore.properties` in the same folder and fill it in.

Both apps share one Rust engine in `crates/`. The desktop app (Slint) is in `apps/desktop`, and the Android app (Kotlin) is in `apps/android`.

## License

SUMM is available under the [MIT License](LICENSE). Release downloads include the licenses of the third-party software they use.

SUMM is not affiliated with Nintendo, GameBanana or any emulator project.
