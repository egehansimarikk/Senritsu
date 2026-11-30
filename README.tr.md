<div align="center">

# Senritsu (旋律)

**%100 Native Rust Çapraz Platform YouTube Music Masaüstü İstemcisi**

[![English](https://img.shields.io/badge/Language-English-7c3aed?style=for-the-badge)](README.md)
[![Türkçe](https://img.shields.io/badge/Dil-Türkçe-ec4899?style=for-the-badge)](README.tr.md)
[![日本語](https://img.shields.io/badge/言語-日本語-38bdf8?style=for-the-badge)](README.ja.md)

[![Rust](https://img.shields.io/badge/Rust-Edition%202024-orange?style=flat-square&logo=rust)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-iced%200.14%20(wgpu)-38bdf8?style=flat-square)](https://iced.rs/)
[![Audio](https://img.shields.io/badge/Ses-Symphonia%20%2B%20cpal-34d399?style=flat-square)](https://github.com/pdeljanov/Symphonia)
[![Lisans](https://img.shields.io/badge/Lisans-GPL--3.0-blue?style=flat-square)](LICENSE)

[English](README.md) | [Türkçe](README.tr.md) | [日本語](README.ja.md)

</div>

---

## Proje Tanıtımı

**Senritsu (旋律)**, ana arayüzünde **gömülü WebView veya Electron kullanmayan**, tamamen **native Rust** ile geliştirilmiş hızlı, hafif ve çapraz platform (Linux & Windows) bir YouTube Music masaüstü istemcisidir.

Senritsu bir tarayıcı motorunu sarmalamak yerine doğrudan YouTube Music **InnerTube (`WEB_REMIX`) API**'si ile haberleşir; GPU hızlandırmalı arayüzünü **`iced 0.14` (`wgpu`)** ve keskin Lucide tarzı vektörel SVG ikonlarla çizer, ses akışlarını **`yt-dlp` + `deno`** üzerinden çözümler ve gerçek zamanlı **10-bant parametrik ekolayzır** destekli **`Symphonia` + `cpal`** motoruyla sesi yerel olarak oynatır.

---

## Mimari Özet

```text
┌───────────────────────────────────────────────────────────────────────────┐
│                     senritsu-app (iced 0.14 / wgpu)                       │
│  Sol Menü • Ana Sayfa • Keşfet • Ara • Kütüphane • Detay • Sözler • EQ    │
│  Lucide SVG İkonlar • Kapak/Avatar LRU+Disk Önbelleği • Yüzen Toast       │
└──────────────┬────────────────────────┬────────────────────────┬──────────┘
               │                        │                        │
               ▼                        ▼                        ▼
┌──────────────────────────┐ ┌─────────────────────┐ ┌──────────────────────┐
│    senritsu-innertube    │ │   senritsu-audio    │ │   senritsu-desktop   │
│ • InnerTube WEB_REMIX    │ │ • Symphonia 0.5     │ │ • MPRIS2 / SMTC      │
│ • SAPISIDHASH Oturum     │ │ • cpal 0.15 + DSP   │ │   (souvlaki)         │
│ • yt-dlp + deno Çözümleme│ │ • 10-Bant Biquad EQ │ │ • Discord RPC        │
│ • TTL Önbellek & Prefetch│ │ • PipeWire / ALSA   │ │   (Test Edilmedi*)   │
│ • LRCLIB Senkron Sözler  │ │   Akıllı Filtreleme │ └──────────────────────┘
└──────────────┬───────────┘ └─────────────────────┘
               │
               ▼ (yalnızca giriş anında, izole ayrı süreç)
┌───────────────────────────────────────────────────────────────────────────┐
│                senritsu-auth + senritsu-auth-helper                       │
│  Tek Seferlik Giriş WebView (WebKitGTK / WebView2) → Vault → Bellek Silme │
└───────────────────────────────────────────────────────────────────────────┘
```

| Crate | Sorumluluk | Temel Teknolojiler |
| :--- | :--- | :--- |
| `senritsu-core` | Veri modelleri, yapılandırma, 6 tema, albüm kapağından renk uyumu, `i18n` (`tr`, `en`, `ja`), marka varlıkları | `serde`, `serde_json` |
| `senritsu-innertube` | InnerTube `WEB_REMIX` istemcisi ve ayrıştırıcısı, `SAPISIDHASH` kimlik doğrulama, `continuation` sayfalama, `yt-dlp` + `deno` çözümleyici, TTL önbellek, LRCLIB senkronize şarkı sözleri | `reqwest`, `tokio`, `sha1`, `yt-dlp`, `deno` |
| `senritsu-audio` | Native ses kod çözme, HTTP ve `ytdlp-pipe://` akış, sonraki şarkı ön-tamponlama, 10-bant parametrik EQ, Linux PipeWire/PulseAudio cihaz filtreleme | `symphonia 0.5`, `cpal 0.15`, `ringbuf` |
| `senritsu-auth` | Bağımsız tek seferlik giriş WebView ikilisi (ana arayüz ikilisine asla bağlanmaz) | `webkit2gtk` (Linux), `wry` + `tao` (Windows) |
| `senritsu-auth-helper` | Gerektiğinde `senritsu-auth` sürecini başlatır, oturum çerezlerini ve profil bilgisini atomik olarak `CredentialVault`'a kaydeder | `directories`, `serde_json` |
| `senritsu-desktop` | Sistem medya tuşları entegrasyonu (Linux MPRIS2 D-Bus / Windows SMTC) ve Discord Rich Presence | `souvlaki`, `discord-rich-presence` |
| `senritsu-app` | GPU hızlandırmalı native masaüstü arayüzü, VSync canvas oynatma çubuğu ve arka plan atmosferi, vektörel SVG ikon seti, asenkron kapak/avatar önbelleği | `iced 0.14` (`wgpu`, `svg`, `image`, `canvas`) |

---

## Özellikler

- **WebView'siz Ana İstemci ve İzole Tek Seferlik Giriş**
  - Ana `senritsu` ikilisi **hiçbir WebView kütüphanesi içermez**.
  - Giriş yapıldığında yalnızca oturum çerezlerini (`SAPISID`, `__Secure-3PAPISID`, `SID` vb.) yakalamak için bağımsız `senritsu-auth` penceresi açılır; çerezler yerel `CredentialVault`'a kaydedildikten sonra süreç tamamen kapatılarak tarayıcı belleği temizlenir.
  - Sol alt profil kartında ve Ayarlar (**Hesap & Gizlilik**) sekmesinde gerçek YouTube Music hesap adınız, `@kullaniciadi` bilginiz, yuvarlak profil fotoğrafınız ve Premium/Standart rozetiniz gösterilir.
- **Otomatik YouTube Music Premium Algılama (256 kbps AAC / 272 kbps Opus)**
  - Çok dilli `account_menu` algılamasına ek olarak `deno` JS runtime destekli `yt-dlp` format doğrulaması (`itag 141` 258 kbps AAC-LC, `itag 774` 272 kbps Opus veya `abr >= 250 kbps`) ile hesap kademesi kesin olarak belirlenir ve kalıcı kaydedilir.
  - 35 dakikalık bellek içi TTL akış URL önbelleği ve sıradaki parçayı arka planda önceden çözümleyip tamponlama (prefetch & prebuffer) sayesinde gecikmesiz geçiş sağlar.
- **Eksiksiz YouTube Music Kataloğu ve Kütüphane Yönetimi**
  - **Ana Sayfa & Keşfet:** Kişiselleştirilmiş hızlı seçimler, önerilen raflar, ruh hali/tür kısayolları ve yüksek çözünürlüklü albüm kapakları.
  - **Kategori Filtreli Arama:** Canlı `chipCloudRenderer` filtre parametreleri (**Tümü**, **Şarkılar**, **Albümler**, **Sanatçılar**, **Çalma Listeleri**), *En İyi Sonuç* (`musicCardShelfRenderer`) ayrıştırması, tıklanabilir albüm/çalma listesi görünümleri ve popüler şarkılarla albümleri listeleyen **Sanatçı (`UC...`)** detay sayfası.
  - **Tam Sayfalamalı (`continuation`) Kütüphane ve Beğenilen Şarkılar:** `VLLM` uç noktası ve tam `continuation` takibi ile 100+ / 246+ beğenilen parçanın tamamını kademeli yükler; *Kütüphanem → Beğenilen Şarkılar* ile *Çalma Listeleri → Beğendiğim müzikler* arasında ortak önbellek ve anlık kalp senkronizasyonu sunar.
  - **Tam Çalma Listesi Yönetimi:** Yeni çalma listesi oluşturma (Özel / Liste Dışı / Herkese Açık), liste silme, şarkı ekleme/çıkarma, liste içi sıralama (`ACTION_MOVE_VIDEO_BEFORE`) ve YouTube Music hesabıyla doğrudan senkronize beğenme/beğeniyi kaldırma.
- **Zaman Damgalı Senkronize (Karaoke) ve Statik Şarkı Sözleri**
  - Öncelikli olarak **LRCLIB** üzerinden zaman damgalı LRC sözlerini çeker, bulunamazsa YouTube Music InnerTube statik sözlerine düşer.
  - Çalan satırı anlık olarak tema rengiyle büyütüp vurgular, otomatik kaydırır ve herhangi bir senkronize satıra tıklayarak o saniyeye sarma desteği sunar.
- **Gerçek Zamanlı Ses Motoru ve 10-Bant Parametrik Ekolayzır**
  - Native `Symphonia` kod çözücü + `cpal` çıkışı ile gerçek zamanlı 10-bant biquad EQ (`-12 dB` / `+12 dB`) ve tek tıkla sıfırlama.
  - Linux'ta akıllı ses çıkış cihazı filtreleme: ham ALSA/HDMI/NVIDIA karmaşasını gizleyerek PipeWire/PulseAudio (`pactl`) üzerinden okunabilir cihaz isimlerini listeler.
- **Anime Temaları, Dinamik Renk Uyumu ve Çoklu Dil (`i18n`) Desteği**
  - 6 yerleşik tema: **Sakura Midnight (Anime)**, **Neo-Tokyo Cyber (Anime)**, **Lo-Fi Rain (Anime)**, **Astral Violet (Anime)**, **Obsidian Dark** ve **Porcelain Light**.
  - Albüm kapağından dinamik vurgu rengi uyumu ve GPU hızlandırmalı hafif anime atmosfer arka plan katmanı.
  - **Türkçe (`tr`)**, **English (`en`)** ve **日本語 (`ja`)** arasında yeniden başlatma gerektirmeyen anlık dil değişimi.
- **Masaüstü Entegrasyonları**
  - **Sistem Medya Tuşları:** Linux **MPRIS2** (D-Bus) ve Windows **SMTC** üzerinden oynat/duraklat/ileri/geri ve parça metadata entegrasyonu.
  - **Discord Rich Presence:** `ActivityType::Listening` ("Dinliyor"), parça adı, sanatçı, albüm kapağı URL'si ve ileri/geri sarmaya duyarlı canlı zaman damgaları ile kodlanmıştır.
    > [!NOTE]
    > **Discord Rich Presence Durumu (Henüz Test Edilmedi):** Discord Rich Presence entegrasyonu `crates/senritsu-desktop/src/discord.rs` içinde eksiksiz olarak yer almaktadır; ancak bölgesel erişim kısıtlamaları nedeniyle **henüz canlı bir Discord ortamında test edilmemiştir**. Discord kapalı veya erişilemez olduğunda hata sessizce yönetilir ve oynatmayı kesinlikle etkilemez.

---

## Gereksinimler

### Çalışma Zamanı Gereksinimleri
- **[`yt-dlp`](https://github.com/yt-dlp/yt-dlp)** — ses akış URL'lerini çözümlemek için gereklidir.
- **[`deno`](https://deno.com/)** — oturumlu YouTube Music Premium (`141` / `774`) akışlarını çözümlemek için önerilen JS çalışma zamanı.

### Derleme Gereksinimleri
- **Rust ve Cargo** (Rust Edition 2024 — [rustup](https://rustup.rs/) üzerinden `rustc 1.85+`).
- **Linux (Debian / Ubuntu / PikaOS):**
  ```bash
  sudo apt install build-essential pkg-config libasound2-dev libgtk-3-dev libwebkit2gtk-4.1-dev libdbus-1-dev
  ```
- **Linux (Arch / Fedora):** Eşdeğer `alsa-lib`, `gtk3`, `webkit2gtk-4.1` ve `dbus` geliştirme paketlerini kurun.
- **Windows:** MSVC Build Tools (Visual Studio C++ iş yükü) ve Microsoft Edge WebView2 Runtime (Windows 10/11'de yerleşik gelir).

---

## Kurulum ve Kaynak Koddan Derleme

1. **Depoyu klonlayın:**
   ```bash
   git clone https://github.com/your-username/Senritsu.git
   cd Senritsu
   ```

2. **Ana istemciyi (`senritsu`) ve izole giriş yardımcısını (`senritsu-auth`) release modunda derleyin:**
   ```bash
   cargo build --workspace --release
   ```

3. **Uygulamayı çalıştırın:**
   ```bash
   ./target/release/senritsu
   ```
   > Windows üzerinde: `.\target\release\senritsu.exe`

4. **Birim testlerini çalıştırın:**
   ```bash
   cargo test --workspace
   ```

---

## Proje Yapısı

```text
Senritsu/
├── Cargo.toml                 # Workspace tanımı ve ortak bağımlılıklar
├── README.md                  # İngilizce ana dokümantasyon
├── README.tr.md               # Türkçe dokümantasyon
├── assets/
│   └── i18n/                  # Yerelleştirme dosyaları (tr.json, en.json, ja.json)
├── packaging/                 # Masaüstü başlatıcı ve paketleme dosyaları
└── crates/
    ├── senritsu-core/         # Modeller, ayarlar, temalar, i18n, marka varlıkları
    ├── senritsu-innertube/    # InnerTube API, parser, yt-dlp çözümleyici, LRCLIB
    ├── senritsu-audio/        # Symphonia + cpal ses motoru ve 10-bant EQ DSP
    ├── senritsu-auth/         # İzole tek seferlik giriş WebView ikilisi
    ├── senritsu-auth-helper/  # Süreç başlatıcı ve yerel CredentialVault
    ├── senritsu-desktop/      # MPRIS2 / SMTC medya tuşları ve Discord RPC
    └── senritsu-app/          # iced (wgpu) arayüz, görünümler, SVG ikonlar, önbellek
```

---

## Destek / Sponsorluk

**Senritsu (旋律)** projesini severek kullanıyor ve geliştirilmesine katkıda bulunmak istiyorsanız Kreosus üzerinden destek olabilirsiniz:

[![Support on Kreosus](https://img.shields.io/badge/Support%20on-Kreosus-ff424d?style=for-the-badge&logo=ko-fi&logoColor=white)](https://kreosus.com/egehansimarikk)

---

## Katkıda Bulunma ve Lisans

Hata bildirimleri, öneriler ve pull request'ler memnuniyetle karşılanır. PR açmadan önce test ve clippy kontrollerini çalıştırabilirsiniz:
```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

Bu proje **[GNU General Public License v3.0 (GPL-3.0)](LICENSE)** lisansı altında açık kaynak olarak sunulmaktadır — Telif Hakkı © 2026 Egehan Şımarık.
