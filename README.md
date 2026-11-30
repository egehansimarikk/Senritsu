<div align="center">

# Senritsu (旋律)

**100% Native Rust Cross-Platform YouTube Music Desktop Client**

[![English](https://img.shields.io/badge/Language-English-7c3aed?style=for-the-badge)](README.md)
[![Türkçe](https://img.shields.io/badge/Dil-Türkçe-ec4899?style=for-the-badge)](README.tr.md)
[![日本語](https://img.shields.io/badge/言語-日本語-38bdf8?style=for-the-badge)](README.ja.md)

[![Rust](https://img.shields.io/badge/Rust-Edition%202024-orange?style=flat-square&logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-iced%200.14%20(wgpu)-38bdf8?style=flat-square)](https://iced.rs/)
[![Audio](https://img.shields.io/badge/Audio-Symphonia%20%2B%20cpal-34d399?style=flat-square)](https://github.com/pdeljanov/Symphonia)
[![License](https://img.shields.io/badge/License-GPL--3.0-blue?style=flat-square)](LICENSE)

[English](README.md) | [Türkçe](README.tr.md) | [日本語](README.ja.md)

</div>

---

## Overview

**Senritsu (旋律)** is a fast, lightweight, cross-platform (Linux & Windows) YouTube Music desktop client built **100% in native Rust** with **zero embedded WebView** in the main application.

Instead of wrapping YouTube Music in Electron or a persistent browser engine, Senritsu communicates directly with YouTube Music's **InnerTube (`WEB_REMIX`) API**, renders a GPU-accelerated interface with **`iced 0.14` (`wgpu`)** and crisp Lucide-style vector SVG icons, resolves high-bitrate streams via **`yt-dlp` + `deno`**, and decodes audio natively through **`Symphonia` + `cpal`** with a real-time **10-band parametric equalizer**.

---

## Architecture

```text
┌───────────────────────────────────────────────────────────────────────────┐
│                     senritsu-app (iced 0.14 / wgpu)                       │
│  Sidebar • Home • Explore • Search • Library • Collection • Lyrics • EQ   │
│  Lucide SVG Icons • Cover/Avatar LRU+Disk Cache • Floating Toast Overlay  │
└──────────────┬────────────────────────┬────────────────────────┬──────────┘
               │                        │                        │
               ▼                        ▼                        ▼
┌──────────────────────────┐ ┌─────────────────────┐ ┌──────────────────────┐
│    senritsu-innertube    │ │   senritsu-audio    │ │   senritsu-desktop   │
│ • InnerTube WEB_REMIX    │ │ • Symphonia 0.5     │ │ • MPRIS2 / SMTC      │
│ • SAPISIDHASH Auth       │ │ • cpal 0.15 + DSP   │ │   (souvlaki)         │
│ • yt-dlp + deno Resolver │ │ • 10-Band Biquad EQ │ │ • Discord RPC        │
│ • TTL Cache & Prefetch   │ │ • PipeWire / ALSA   │ │   (Untested*)        │
│ • LRCLIB Synced Lyrics   │ │   Smart Filtering   │ └──────────────────────┘
└──────────────┬───────────┘ └─────────────────────┘
               │
               ▼ (on-demand only, isolated process)
┌───────────────────────────────────────────────────────────────────────────┐
│                senritsu-auth + senritsu-auth-helper                       │
│  One-shot Login WebView (WebKitGTK / WebView2) → CredentialVault → Exit   │
└───────────────────────────────────────────────────────────────────────────┘
```

| Crate | Responsibility | Key Technologies |
| :--- | :--- | :--- |
| `senritsu-core` | Domain models, app config, 6 themes, adaptive accent extraction, `i18n` (`en`, `tr`, `ja`), brand assets | `serde`, `serde_json` |
| `senritsu-innertube` | InnerTube `WEB_REMIX` client & parser, `SAPISIDHASH` auth, `continuation` pagination, `yt-dlp` + `deno` stream resolver, TTL cache, LRCLIB synced lyrics | `reqwest`, `tokio`, `sha1`, `yt-dlp`, `deno` |
| `senritsu-audio` | Native audio decoding, HTTP & `ytdlp-pipe://` streaming, next-track prebuffering, 10-band parametric EQ, Linux PipeWire/PulseAudio device filtering | `symphonia 0.5`, `cpal 0.15`, `ringbuf` |
| `senritsu-auth` | Standalone one-shot login WebView binary (never linked into the main UI binary) | `webkit2gtk` (Linux), `wry` + `tao` (Windows) |
| `senritsu-auth-helper` | Launches `senritsu-auth` on demand and persists session cookies & profile metadata atomically | `directories`, `serde_json` |
| `senritsu-desktop` | Native OS media key integration (Linux MPRIS2 D-Bus / Windows SMTC) & Discord Rich Presence | `souvlaki`, `discord-rich-presence` |
| `senritsu-app` | GPU-accelerated native desktop UI, VSync canvas seekbar & ambient backdrop, SVG icon set, async cover/avatar cache | `iced 0.14` (`wgpu`, `svg`, `image`, `canvas`) |

---

## Features

- **Zero-WebView Main Client & Isolated One-Shot Login**
  - The main `senritsu` binary links **zero WebView libraries**.
  - Signing in spawns the standalone `senritsu-auth` helper window solely to capture YouTube Music session cookies (`SAPISID`, `__Secure-3PAPISID`, `SID`, etc.), saves them to the local `CredentialVault`, and exits immediately—releasing all browser memory.
  - Displays your real YouTube Music account name, `@handle`, and round profile avatar in both the sidebar and Settings (`Account & Privacy`).
- **Automatic YouTube Music Premium Detection (256k AAC / 272k Opus)**
  - Multilingual `account_menu` detection plus authoritative `yt-dlp` format verification (`itag 141` 258 kbps AAC-LC, `itag 774` 272 kbps Opus, or `abr >= 250 kbps`) with `deno` JS runtime support.
  - In-memory TTL stream URL caching (35 min) and silent next-track prefetching & prebuffering for near-instant playback transitions.
- **Complete YouTube Music Catalog & Library Management**
  - **Home & Explore:** Curated quick picks, personalized feeds, and mood/genre shortcuts with high-resolution artwork.
  - **Filtered Search:** Live `chipCloudRenderer` filter parameters (**All**, **Songs**, **Albums**, **Artists**, **Playlists**), Top Result (`musicCardShelfRenderer`) parsing, clickable Album/Playlist views, and clickable **Artist (`UC...`)** detail pages showing top songs and albums.
  - **Full-Pagination Library & Liked Songs:** Uses `VLLM` + full InnerTube `continuation` pagination to load 100+ / 246+ liked tracks progressively, with shared cache and instant heart synchronization between *Library → Liked Songs* and *Playlists → Liked Music*.
  - **Full Playlist CRUD:** Create playlists (Private / Unlisted / Public), delete owned playlists, add/remove tracks, reorder tracks (`ACTION_MOVE_VIDEO_BEFORE`), and like/unlike tracks synced directly with YouTube Music.
- **Time-Synchronized (Karaoke) & Static Lyrics**
  - Queries **LRCLIB** first for timestamped LRC lyrics with automatic fallback to InnerTube static lyrics.
  - Highlights the active lyric line in real time, auto-scrolls smoothly as the song progresses, and supports **click-to-seek** on any synced line.
- **Real-Time Audio Engine & 10-Band Parametric Equalizer**
  - Native `Symphonia` decoding + `cpal` output with a real-time 10-band biquad EQ (`-12 dB` to `+12 dB`) and one-click reset.
  - Smart Linux audio output device filtering: prefers clean PipeWire/PulseAudio descriptions (`pactl`) and hides raw ALSA/HDMI/NVIDIA clutter.
- **Themes, Adaptive Accent & Multi-Language (`i18n`) UI**
  - 6 built-in themes: **Sakura Midnight (Anime)**, **Neo-Tokyo Cyber (Anime)**, **Lo-Fi Rain (Anime)**, **Astral Violet (Anime)**, **Obsidian Dark**, and **Porcelain Light**.
  - Optional dynamic accent color blending from album artwork and subtle GPU-accelerated anime atmosphere backdrop.
  - Instant UI language switching between **English (`en`)**, **Türkçe (`tr`)**, and **日本語 (`ja`)**.
- **Desktop Integrations**
  - **OS Media Controls:** Native Linux **MPRIS2** (D-Bus) and Windows **SMTC** play/pause/next/previous/metadata support.
  - **Discord Rich Presence:** Implemented with `ActivityType::Listening`, track details, artist state, album artwork URL, and live seek-aware timestamps.
    > [!NOTE]
    > **Discord Rich Presence Status (Untested):** The Discord Rich Presence integration is fully implemented in `crates/senritsu-desktop/src/discord.rs`, however it has **not yet been tested in a live Discord environment** due to regional access restrictions. It fails silently and will never crash or block playback if Discord is unavailable.

---

## Requirements

### Runtime Dependencies
- **[`yt-dlp`](https://github.com/yt-dlp/yt-dlp)** — required for audio stream extraction.
- **[`deno`](https://deno.com/)** — recommended JS runtime for `yt-dlp` YouTube Music Premium (`141` / `774`) stream extraction.

### Build Dependencies
- **Rust & Cargo** (Rust Edition 2024 — `rustc 1.85+` via [rustup](https://rustup.rs/)).
- **Linux (Debian / Ubuntu / PikaOS):**
  ```bash
  sudo apt install build-essential pkg-config libasound2-dev libgtk-3-dev libwebkit2gtk-4.1-dev libdbus-1-dev
  ```
- **Linux (Arch / Fedora):** Install the equivalent `alsa-lib`, `gtk3`, `webkit2gtk-4.1`, and `dbus` development packages.
- **Windows:** MSVC Build Tools (Visual Studio C++ workload) and Microsoft Edge WebView2 Runtime (pre-installed on Windows 10/11).

---

## Building & Running from Source

1. **Clone the repository:**
   ```bash
   git clone https://github.com/your-username/Senritsu.git
   cd Senritsu
   ```

2. **Build both the main client (`senritsu`) and the isolated login helper (`senritsu-auth`) in release mode:**
   ```bash
   cargo build --workspace --release
   ```

3. **Run Senritsu:**
   ```bash
   ./target/release/senritsu
   ```
   > On Windows: `.\target\release\senritsu.exe`

4. **Run the unit test suite:**
   ```bash
   cargo test --workspace
   ```

---

## Project Structure

```text
Senritsu/
├── Cargo.toml                 # Workspace manifest & shared dependencies
├── README.md                  # English documentation
├── README.tr.md               # Turkish documentation
├── assets/
│   └── i18n/                  # Localization files (en.json, tr.json, ja.json)
├── packaging/                 # Desktop entry & packaging helpers
└── crates/
    ├── senritsu-core/         # Models, config, themes, i18n, brand assets
    ├── senritsu-innertube/    # InnerTube API, parser, yt-dlp resolver, LRCLIB
    ├── senritsu-audio/        # Symphonia + cpal audio engine & 10-band EQ DSP
    ├── senritsu-auth/         # Isolated one-shot login WebView binary
    ├── senritsu-auth-helper/  # Process launcher & local CredentialVault
    ├── senritsu-desktop/      # MPRIS2 / SMTC media controls & Discord RPC
    └── senritsu-app/          # iced (wgpu) UI, views, SVG icons, cover cache
```

---

## Support / Sponsor

If you enjoy using **Senritsu (旋律)** and want to support its ongoing development, you can sponsor the project on Kreosus:

[![Support on Kreosus](https://img.shields.io/badge/Support%20on-Kreosus-ff424d?style=for-the-badge&logo=ko-fi&logoColor=white)](https://kreosus.com/egehansimarikk)

---

## Contributing & License

Contributions, bug reports, and pull requests are welcome! Before opening a PR, please ensure:
```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

Licensed under the **[GNU General Public License v3.0 (GPL-3.0)](LICENSE)** — Copyright © 2026 Egehan Şımarık.
