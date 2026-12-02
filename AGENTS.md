# AGENTS.md — Senritsu (旋律) Engineering Guide

This guide is the authoritative reference for AI coding agents (Google Antigravity, Claude Code, etc.) and human contributors working on **Senritsu (旋律)**.

---

## 1. Project Identity & Overview

- **Name:** Senritsu (旋律)
- **Repository:** `https://github.com/egehansimarikk/Senritsu`
- **License:** `GPL-3.0-only` (`LICENSE`, workspace `Cargo.toml`)
- **Language / Edition:** Rust (Edition `2024`, Cargo `resolver = "3"`)
- **UI Framework:** `iced 0.14` (`wgpu`, `tokio`, `svg`, `image`, `canvas`, `advanced`) — **100% native GPU-accelerated Rust UI with ZERO embedded WebView** in the main application binary (`senritsu`).
- **Targets:** Cross-platform **Linux** (`.deb`, `.rpm`, portable `.tar.gz`) and **Windows x64** (Inno Setup `.exe`).
- **Aesthetic:** Anime-inspired glassmorphic dark/light themes (`Sakura Midnight`, `Astral Violet`, `Obsidian Dark`, `Porcelain Light`, etc.), adaptive album-art accent blending, and optional atmospheric backdrop layers.

---

## 2. Workspace Architecture

Root workspace manifest: `Cargo.toml` (all 7 member crates inherit `version.workspace = true`, `edition.workspace = true`, and `license.workspace = true`).

| Crate | Binary / Lib | Responsibility & Key Modules |
| :--- | :--- | :--- |
| `crates/senritsu-core` | `lib` | Shared domain models (`models.rs`: `Track`, `Lyrics`, `LyricLine`, `PlaybackEffect`, `VisualizerMode`, `AudioQuality`, `PremiumMode`, `AuthState`), persistent JSON config & managed paths (`config.rs`: `AppConfig`, `managed_bin_dir`, `managed_ytdlp_path`), i18n loader (`i18n.rs`), anime theme palettes & adaptive accent extraction (`theme.rs`), procedural window icon & brand metadata (`brand.rs`), and pure-Rust Japanese Hepburn Romaji + Cyrillic transliteration (`transliterate.rs`). |
| `crates/senritsu-innertube` | `lib` | Async YouTube Music `youtubei/v1` API client (`client.rs`), `SAPISIDHASH` cookie authentication (`auth.rs`), JSON/LRC/LRCLIB parsers (`parser.rs`), adaptive stream selector (`stream.rs`), and cross-platform `yt-dlp` stream resolver & binary manager (`ytdlp.rs`: `find_ytdlp_with_source`, `detect_ytdlp_status`, `download_or_update_ytdlp`). |
| `crates/senritsu-audio` | `lib` | Native audio playback engine (`engine.rs`: `AudioEngine`, `AudioClock`), Symphonia decoder (`decoder.rs`), progressive HTTP + `ytdlp-pipe://` fallback streamer (`stream_source.rs`), pure-Rust real-time stereo DSP pipeline (`dsp.rs`: 10-band parametric EQ, `Normal`, `Nightcore 1.20x`, `Slowed + Reverb 0.84x`), lock-free 512-point radix-2 FFT 32-band spectrum analyzer (`visualizer.rs`), and filtered OS output device enumeration (`output.rs`). |
| `crates/senritsu-desktop` | `lib` | OS media controls via `souvlaki` (`media_controls.rs`: Linux MPRIS2 D-Bus & Windows SMTC `MediaControlsBridge`) and Discord Rich Presence (`discord.rs`: `DiscordPresence`). |
| `crates/senritsu-auth-helper` | `lib` | Isolated cookie vault (`CredentialVault`) and launcher for the one-shot login helper binary. Main app strictly depends on it with `default-features = false` so no WebView (`webkit2gtk` / `wry` / `tao`) is ever linked into `senritsu`. |
| `crates/senritsu-auth` | `bin` (`senritsu-auth`) | Standalone one-shot login helper window (`main.rs`, `linux_webkit.rs`) that opens Google/YouTube Music login, captures session cookies, persists them, and exits completely from memory. |
| `crates/senritsu-app` | `bin` (`senritsu`) | Main `iced` application (`main.rs`, `app.rs`), Windows resource embedding (`build.rs`), LRU cover cache (`cover_cache.rs`), Lucide-style SVG icon registry (`icons.rs`), glassmorphic theme styling (`style.rs`), GitHub Releases auto-updater (`updater.rs`), and UI views under `src/views/` (`backdrop.rs`, `collection.rs`, `explore.rs`, `home.rs`, `library.rs`, `lyrics.rs`, `player_bar.rs`, `playlist_modals.rs`, `search.rs`, `settings.rs`, `sidebar.rs`, `visualizer.rs`). |

### Data Flow Summary
1. **Discovery & Auth:** `senritsu-app` → `senritsu-innertube` (`InnerTubeClient`) → YouTube Music `youtubei/v1` API + LRCLIB synced lyrics.
2. **Stream Resolution:** `InnerTubeClient` resolves playable audio URLs (and `ytdlp-pipe://` fallbacks) via `ytdlp.rs` with TTL caching and in-flight deduplication.
3. **Audio & DSP:** `senritsu-audio` (`ProgressiveHttpSource` → `Symphonia` → `DspPipeline` [Resampler/Reverb/10-Band EQ/Volume] → `SpectrumAnalyzer` → `cpal` output callback). The `cpal` audio callback must remain **strictly lock-free and allocation-free**.
4. **UI Rendering:** `senritsu-app` reads lock-free atomics from `AudioClock` (playback position, RMS, 32-band FFT spectrum) inside `iced::widget::Canvas` widgets (`SeekbarProgram`, `AudioVisualizer`) so 60 FPS visual updates never trigger full widget-tree rebuilds.

### Non-Rust Repository Directories
- `assets/brand/senritsu-logo.svg` — Official vector logo.
- `assets/i18n/{en,tr,ja}.json` — Localization dictionaries (English, Turkish, Japanese).
- `installer/` — Active Windows Inno Setup 6 script (`senritsu.iss`), multi-res `senritsu.ico`, and wizard bitmaps (`wizard-banner.bmp`, `wizard-small.bmp`).
- `packaging/linux/` — `.desktop`, 256×256 `.png`, `install.sh`, `uninstall.sh`, and `build-deb.sh`.
- `packaging/windows/` — Secondary Inno Setup template (`senritsu.iss`).
- `.github/workflows/release.yml` — Automated Linux (`.deb`, `.rpm`, `.tar.gz`) + Windows (`Senritsu-Setup-v*-windows-x64.exe`) CI/CD release pipeline.
- `.github/FUNDING.yml` — Kreosus sponsorship configuration.

---

## 3. Build, Test & Quality Rules

1. **Mandatory Verification After Every Change:**
   ```bash
   cargo check --workspace
   cargo test --workspace
   ```
   - Both commands **must pass with 0 errors and 0 compiler warnings** before considering any task complete.
   - For release validation (when requested or before tagging), also run `cargo build --workspace --release`.
   - In offline environments, append `--offline` to Cargo commands.
2. **Localization (`i18n`) Parity:**
   - Every user-visible string must live in `assets/i18n/en.json`, `assets/i18n/tr.json`, and `assets/i18n/ja.json`.
   - Adding a key to `en.json` without adding it to `tr.json` and `ja.json` will fail the `i18n::tests::all_locales_cover_english_keys` unit test.
3. **Zero Embedded WebView in `senritsu`:**
   - Never add `webkit2gtk`, `wry`, or `tao` dependencies to `crates/senritsu-app/Cargo.toml`. All WebView login logic belongs strictly in `crates/senritsu-auth`.
4. **Pure-Rust DSP & Transliteration:**
   - Keep `senritsu-audio` DSP/FFT and `senritsu-core` transliteration free of external C library dependencies so cross-platform CI builds remain fast and reliable.

---

## 4. Platform-Specific Critical Rules

### Windows (`#[cfg(target_os = "windows")]`)
- **Hide Release Console Window:** `crates/senritsu-app/src/main.rs` **must** keep `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` as the very first line so release `.exe` builds never flash a black CMD window while debug builds retain console logs.
- **No `CREATE_NO_WINDOW` Regression:** Any child process spawned on Windows (`yt-dlp.exe`, etc.) must set `const CREATE_NO_WINDOW: u32 = 0x0800_0000; cmd.creation_flags(CREATE_NO_WINDOW);`.
- **SMTC / `souvlaki` Requires Real Win32 `HWND`:**
  - **Never** call `souvlaki::MediaControls::new` with `hwnd: None` on Windows — it panics unconditionally.
  - Initialize `MediaControlsBridge::disabled()` in `SenritsuApp::new`, then listen to `iced::window::open_events()` (plus `iced::window::oldest()` fallback) and extract the real Win32 `HWND` via `iced::window::run(id, |w| ... RawWindowHandle::Win32(win32))`, then call `media_controls.init_with_hwnd(...)`.
  - Keep `std::panic::catch_unwind` around `MediaControls::new` and `mc.attach` so SMTC errors degrade gracefully instead of crashing the app.
- **Windows 11 SMTC Identity (`ProductName` & `AppUserModelID`):**
  - `crates/senritsu-app/build.rs` embeds `ProductName = "Senritsu"`, `FileDescription = "Senritsu"`, and `installer/senritsu.ico` via `winresource`.
  - `main.rs` calls `shell32::SetCurrentProcessExplicitAppUserModelID("com.egehansimarikk.senritsu")` on startup.
  - `installer/senritsu.iss` must keep the exact same `AppUserModelID: "com.egehansimarikk.senritsu"` on Start Menu and Desktop shortcuts.
- **Bundled + Managed `yt-dlp.exe`:**
  - Resolution priority: `SENRITSU_YTDLP_PATH` → `%LOCALAPPDATA%\senritsu\Senritsu\data\bin\yt-dlp.exe` → `current_exe().parent()/yt-dlp.exe` → system `PATH`.
  - `.github/workflows/release.yml` downloads `yt-dlp.exe` into `target\release\yt-dlp.exe`, and `installer/senritsu.iss` packages `..\target\release\yt-dlp.exe` into `{app}`.

### Linux (`#[cfg(not(target_os = "windows"))]`)
- **Polkit / `pkexec` Auto-Updater Lifecycle:**
  - **Never** spawn `pkexec` and immediately call `iced::exit()` — exiting the parent kills or aborts the Polkit authentication flow mid-password.
  - Run `updater::install_and_restart` inside `tokio::task::spawn_blocking`, wait for `pkexec` (`/tmp/senritsu-update.sh`) to complete, keep the app open with a clear error if Polkit is cancelled (exit codes `126`/`127`) or fails, and only call `iced::exit()` after spawning the updated binary detached via `setsid -f` / `nohup` in the user's normal session.
- **Managed `yt-dlp` Binary:**
  - Managed path: `~/.local/share/senritsu/bin/yt-dlp` (via `AppConfig::managed_ytdlp_path()`).
  - Atomic `.tmp` download must apply `0o755` (`std::os::unix::fs::PermissionsExt`) before renaming into place.
  - Download URL selects `yt-dlp_linux` (`x86_64`) or `yt-dlp_linux_aarch64` (`aarch64`).

---

## 5. Coding, UI & Release Standards

- **Never Block the `iced` UI Thread:**
  - All network I/O, disk-heavy operations, subprocesses (`yt-dlp --version`, `pkexec`), and OS audio device enumeration (`list_output_devices` — WASAPI COM / `pactl`) must run via `Task::perform` / `tokio::task::spawn_blocking`, never synchronously inside `SenritsuApp::new` or `update`.
- **Layout Height Discipline in `iced`:**
  - Any `stack!` containing a `canvas` background (such as `AudioVisualizer` in `views/player_bar.rs`) must lock its explicit height (`Length::Fixed(...)`) on the canvas, stack, and outer container so it never steals `Length::Fill` vertical space from the main workspace row.
- **Crash Reporting (`crash.log`):**
  - Keep `install_panic_hook()` at the start of `main()` in `crates/senritsu-app/src/main.rs` so unexpected panics on both Windows and Linux are appended with version, OS/arch, location, payload, and `Backtrace` to `<data_local_dir>/crash.log`.
- **Version & Release Discipline:**
  - When bumping versions, keep all version locations synchronized:
    - Root `Cargo.toml` (`[workspace.package] version`)
    - `installer/senritsu.iss` (`#define AppVersion`)
    - `packaging/windows/senritsu.iss` (`#define AppVersion`)
    - `packaging/linux/build-deb.sh` (`VERSION=`)
    - `.github/workflows/release.yml` (release notes `body:` and example tag)
  - Validate `.github/workflows/release.yml` YAML syntax (`python3 -c "import yaml; yaml.safe_load(open('.github/workflows/release.yml'))"`) whenever modifying CI workflows.
