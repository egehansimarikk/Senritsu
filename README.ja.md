<div align="center">

# Senritsu (旋律)

**100% ネイティブ Rust 製 クロスプラットフォーム YouTube Music デスクトップクライアント**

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

## 概要

**Senritsu (旋律)** は、メインアプリケーションに **組み込み WebView や Electron を一切使用せず**、**100% ネイティブ Rust** で構築された高速・軽量なクロスプラットフォーム（Linux / Windows）YouTube Music デスクトップクライアントです。

ブラウザエンジンをラップする代わりに、YouTube Music の **InnerTube (`WEB_REMIX`) API** と直接通信し、**`iced 0.14` (`wgpu`)** と Lucide スタイルのベクター SVG アイコンで GPU アクセラレーションされた UI を描画します。音声ストリームは **`yt-dlp` + `deno`** で解決し、リアルタイム **10バンド・パラメトリックイコライザー**を備えた **`Symphonia` + `cpal`** エンジンでネイティブに再生します。

---

## アーキテクチャ

```text
┌───────────────────────────────────────────────────────────────────────────┐
│                     senritsu-app (iced 0.14 / wgpu)                       │
│  サイドバー • ホーム • 探索 • 検索 • ライブラリ • 詳細 • 歌詞 • EQ        │
│  Lucide SVG アイコン • カバー/アバター LRU+ディスクキャッシュ • トースト  │
└──────────────┬────────────────────────┬────────────────────────┬──────────┘
               │                        │                        │
               ▼                        ▼                        ▼
┌──────────────────────────┐ ┌─────────────────────┐ ┌──────────────────────┐
│    senritsu-innertube    │ │   senritsu-audio    │ │   senritsu-desktop   │
│ • InnerTube WEB_REMIX    │ │ • Symphonia 0.5     │ │ • MPRIS2 / SMTC      │
│ • SAPISIDHASH 認証       │ │ • cpal 0.15 + DSP   │ │   (souvlaki)         │
│ • yt-dlp + deno リゾルバ │ │ • 10バンド Biquad EQ│ │ • Discord RPC        │
│ • TTLキャッシュ & 先読み │ │ • PipeWire / ALSA   │ │   (未検証 / Untested)│
│ • LRCLIB 同期歌詞        │ │   スマートフィルタ  │ └──────────────────────┘
└──────────────┬───────────┘ └─────────────────────┘
               │
               ▼ (ログイン時のみ起動・分離プロセス)
┌───────────────────────────────────────────────────────────────────────────┐
│                senritsu-auth + senritsu-auth-helper                       │
│  ワンショットログイン WebView (WebKitGTK / WebView2) → Vault → 即時終了   │
└───────────────────────────────────────────────────────────────────────────┘
```

| クレート | 役割 | 主な技術 |
| :--- | :--- | :--- |
| `senritsu-core` | ドメインモデル、設定、6種のテーマ、アルバムアート連動アクセント抽出、`i18n` (`en`, `tr`, `ja`)、ブランド資産 | `serde`, `serde_json` |
| `senritsu-innertube` | InnerTube `WEB_REMIX` クライアント＆パーサー、`SAPISIDHASH` 認証、`continuation` ページネーション、`yt-dlp` + `deno` リゾルバ、TTL キャッシュ、LRCLIB 同期歌詞 | `reqwest`, `tokio`, `sha1`, `yt-dlp`, `deno` |
| `senritsu-audio` | ネイティブ音声デコード、HTTP / `ytdlp-pipe://` ストリーミング、次曲プリバッファ、10バンド・パラメトリック EQ、Linux PipeWire/PulseAudio 出力フィルタ | `symphonia 0.5`, `cpal 0.15`, `ringbuf` |
| `senritsu-auth` | 独立したワンショット・ログイン用 WebView バイナリ（メイン UI バイナリにはリンクされません） | `webkit2gtk` (Linux), `wry` + `tao` (Windows) |
| `senritsu-auth-helper` | ログイン時に `senritsu-auth` を起動し、セッション Cookie とプロフィール情報を `CredentialVault` へアトミックに保存 | `directories`, `serde_json` |
| `senritsu-desktop` | OS ネイティブメディアキー連携（Linux MPRIS2 D-Bus / Windows SMTC）および Discord Rich Presence | `souvlaki`, `discord-rich-presence` |
| `senritsu-app` | GPU アクセラレーションされたデスクトップ UI、VSync Canvas シークバー＆背景演出、SVG アイコンセット、非同期カバー／アバターキャッシュ | `iced 0.14` (`wgpu`, `svg`, `image`, `canvas`) |

---

## 主な機能

- **WebView 非依存のメインクライアント＆分離ログイン**
  - メインの `senritsu` バイナリは **WebView ライブラリを一切リンクしません**。
  - ログイン時のみ独立プロセス `senritsu-auth` を起動して YouTube Music のセッション Cookie（`SAPISID`、`__Secure-3PAPISID`、`SID` 等）を取得し、ローカルの `CredentialVault` に保存後ただちに終了してブラウザメモリを完全に解放します。
  - サイドバー下部および設定（**アカウントとプライバシー**）に実際のアカウント名、`@handle`、円形プロフィールアバター、Premium/スタンダードバッジを表示します。
- **YouTube Music Premium 自動判定（256 kbps AAC / 272 kbps Opus）**
  - 多言語対応の `account_menu` 判定に加え、`deno` JS ランタイムを併用した `yt-dlp` フォーマット検証（`itag 141` 258 kbps AAC-LC / `itag 774` 272 kbps Opus / `abr >= 250 kbps`）で Premium 契約を確実に認識・永続化します。
  - 35 分間のメモリ内 TTL ストリーム URL キャッシュと、次曲のバックグラウンド先読み（Prefetch & Prebuffer）により、ほぼ待ち時間なしで再生を開始できます。
- **充実したカタログ閲覧＆ライブラリ管理**
  - **ホーム＆探索:** クイックピック、パーソナライズ推薦、ムード／ジャンル別ショートカットを高解像度アートワーク付きで表示。
  - **カテゴリフィルタ対応検索:** 動的な `chipCloudRenderer` パラメータ（**すべて**、**曲**、**アルバム**、**アーティスト**、**プレイリスト**）、トップ結果（`musicCardShelfRenderer`）、クリック可能なアルバム／プレイリスト詳細、人気曲とアルバム一覧を表示する **アーティスト（`UC...`）** 詳細ビューに対応。
  - **フルページネーション（`continuation`）対応ライブラリ＆高く評価した音楽:** `VLLM` エンドポイントと完全な `continuation` 追跡により 100 曲・246 曲以上の高く評価した曲を段階的に全件読み込み、*ライブラリ → 高く評価した曲* と *プレイリスト → 高く評価した音楽* でキャッシュとハート状態をリアルタイム同期します。
  - **プレイリスト完全管理:** プレイリストの作成（非公開／限定公開／公開）、削除、曲の追加・削除、曲順の並べ替え（`ACTION_MOVE_VIDEO_BEFORE`）、高評価の同期に対応。
- **タイムスタンプ付き同期歌詞（カラオケ）＆静的歌詞**
  - まず **LRCLIB** からタイムスタンプ付き LRC 歌詞を取得し、見つからない場合は YouTube Music InnerTube の静的歌詞へ自動フォールバックします。
  - 再生中の行をハイライトして自動スクロールし、任意の行をクリックしてその位置へシークできます。
- **リアルタイム音声エンジン＆10バンド・パラメトリックイコライザー**
  - `Symphonia` + `cpal` によるネイティブ再生と、`-12 dB` 〜 `+12 dB` の 10 バンド Biquad EQ（ワンクリックリセット対応）。
  - Linux では PipeWire / PulseAudio（`pactl`）の分かりやすいデバイス名を優先表示し、不要な ALSA / HDMI / NVIDIA 項目を自動的に非表示にします。
- **アニメテーマ・動的アクセントカラー・多言語（`i18n`）対応**
  - 6 種類のテーマを内蔵：**Sakura Midnight (Anime)**、**Neo-Tokyo Cyber (Anime)**、**Lo-Fi Rain (Anime)**、**Astral Violet (Anime)**、**Obsidian Dark**、**Porcelain Light**。
  - アルバムアートからの動的アクセントカラー抽出と、GPU 描画のアニメ雰囲気レイヤーを搭載。
  - **日本語 (`ja`)**、**English (`en`)**、**Türkçe (`tr`)** を再起動なしで即座に切り替え可能です。
- **デスクトップ統合**
  - **システムメディアコントロール:** Linux **MPRIS2** (D-Bus) および Windows **SMTC** に対応。
  - **Discord Rich Presence:** `ActivityType::Listening`（再生中）、曲名、アーティスト、アルバムカバー URL、シーク連動タイムスタンプを実装済みです。
    > [!NOTE]
    > **Discord Rich Presence について（未検証 / Untested）:** Discord Rich Presence 連携は `crates/senritsu-desktop/src/discord.rs` に実装されていますが、地域的なアクセス制限のため **実際の Discord 環境でのライブ動作検証はまだ行われていません（未検証 / Untested）**。Discord が起動していない、または接続できない場合でもエラーは静かに処理され、再生には影響しません。

---

## 動作要件

### ランタイム依存
- **[`yt-dlp`](https://github.com/yt-dlp/yt-dlp)** — 音声ストリームの抽出に必要です。
- **[`deno`](https://deno.com/)** — ログイン済み YouTube Music Premium（`141` / `774`）ストリーム抽出に推奨される JS ランタイムです。

### ビルド依存
- **Rust & Cargo**（Rust Edition 2024 — [rustup](https://rustup.rs/) より `rustc 1.85+`）。
- **Linux (Debian / Ubuntu / PikaOS):**
  ```bash
  sudo apt install build-essential pkg-config libasound2-dev libgtk-3-dev libwebkit2gtk-4.1-dev libdbus-1-dev
  ```
- **Linux (Arch / Fedora):** 同等の `alsa-lib`、`gtk3`、`webkit2gtk-4.1`、`dbus` 開発パッケージをインストールしてください。
- **Windows:** MSVC Build Tools（Visual Studio C++ ワークロード）および Microsoft Edge WebView2 Runtime（Windows 10/11 に標準搭載）。

---

## ソースからのビルドと実行

1. **リポジトリをクローン:**
   ```bash
   git clone https://github.com/your-username/Senritsu.git
   cd Senritsu
   ```

2. **メインクライアント（`senritsu`）と分離ログインヘルパー（`senritsu-auth`）をリリースビルド:**
   ```bash
   cargo build --workspace --release
   ```

3. **起動:**
   ```bash
   ./target/release/senritsu
   ```
   > Windows の場合: `.\target\release\senritsu.exe`

4. **ユニットテストの実行:**
   ```bash
   cargo test --workspace
   ```

---

## プロジェクト構成

```text
Senritsu/
├── Cargo.toml                 # ワークスペース定義および共通依存関係
├── LICENSE                    # GNU General Public License v3.0 (GPL-3.0)
├── README.md                  # 英語ドキュメント
├── README.tr.md               # トルコ語ドキュメント
├── README.ja.md               # 日本語ドキュメント
├── assets/
│   └── i18n/                  # 多言語リソース (en.json, tr.json, ja.json)
├── packaging/                 # デスクトップエントリ＆パッケージング補助
└── crates/
    ├── senritsu-core/         # モデル、設定、テーマ、i18n、ブランド資産
    ├── senritsu-innertube/    # InnerTube API、パーサー、yt-dlp、LRCLIB
    ├── senritsu-audio/        # Symphonia + cpal 音声エンジン＆10バンド EQ
    ├── senritsu-auth/         # 分離ワンショットログイン WebView バイナリ
    ├── senritsu-auth-helper/  # プロセス起動＆ローカル CredentialVault
    ├── senritsu-desktop/      # MPRIS2 / SMTC メディア制御＆Discord RPC
    └── senritsu-app/          # iced (wgpu) UI、ビュー、SVG アイコン、キャッシュ
```

---

## サポート / スポンサー

**Senritsu (旋律)** を気に入っていただけたら、Kreosus を通じて継続的な開発を支援していただけます：

[![Support on Kreosus](https://img.shields.io/badge/Support%20on-Kreosus-ff424d?style=for-the-badge&logo=ko-fi&logoColor=white)](https://kreosus.com/egehansimarikk)

---

## コントリビューション＆ライセンス

バグ報告、機能提案、プルリクエストを歓迎します。PR を作成する前に以下のチェックを実行してください：
```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

本プロジェクトは **[GNU General Public License v3.0 (GPL-3.0)](LICENSE)** ライセンスの下で公開されています — Copyright © 2026 Egehan Şımarık.
