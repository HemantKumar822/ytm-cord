<div align="center">
  <h1>ytm-cord</h1>
  <p><strong>A lightweight, browserless, open-source Discord music bot in Rust.</strong></p>
  <p>Powered by <a href="https://github.com/grapedjuice/ytm-rs"><code>ytm-rs</code></a>'s YouTube Music engine and <a href="https://github.com/serenity-rs/songbird"><code>songbird</code></a> with DAVE E2EE. No Electron, no headless browser, and no screen-sharing workarounds.</p>

  <p>
    <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-edition%202024-dea584?style=flat-square&logo=rust&logoColor=white" alt="Rust Edition 2024"></a>
    <a href="https://github.com/serenity-rs/songbird"><img src="https://img.shields.io/badge/Songbird-0.6.1%20%2B%20DAVE%20E2EE-5865f2?style=flat-square&logo=discord&logoColor=white" alt="Songbird + DAVE E2EE"></a>
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-333?style=flat-square" alt="Platforms: Windows, Linux, macOS">
    <a href="LICENSE"><img src="https://img.shields.io/github/license/HemantKumar822/ytm-cord?style=flat-square&color=333" alt="License: GPL-3.0"></a>
    <a href="https://github.com/HemantKumar822/ytm-cord/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/HemantKumar822/ytm-cord/ci.yml?branch=main&style=flat-square&label=CI" alt="GitHub CI"></a>
  </p>

  <p>
    <a href="#why-ytm-cord">Why ytm-cord</a> ·
    <a href="#features">Features</a> ·
    <a href="#discord-bot-setup">Discord Bot Setup</a> ·
    <a href="#build--run">Build &amp; Run</a> ·
    <a href="#slash-commands">Slash Commands</a> ·
    <a href="#acknowledgements">Acknowledgements</a>
  </p>
</div>

---

## Why ytm-cord

Most self-hosted music setups rely on Electron wrappers, headless browsers, or external `yt-dlp` subprocess pipelines. **`ytm-cord`** takes the pure audio-streaming core of [`grapedjuice/ytm-rs`](https://github.com/grapedjuice/ytm-rs) into a headless library crate (`ytm-engine`) and wires it directly to Discord voice channels via `serenity`, `poise`, and `songbird`.

- **Zero desktop or GUI bloat:** Strips out `egui`, `eframe`, `wgpu`, `openh264`, `wry`, `tao`, `cpal`, AirPlay/Chromecast, and system-tray crates.
- **Native Rust streaming pipeline:** Resolves YouTube Music tracks and streams audio natively in memory using parallel HTTP range workers and pure-Rust decoders (`symphonia`, `rusty-opus`, `rodio`, `mpeg2ts-reader`).
- **Ready for modern Discord voice:** Supports Discord's mandatory **DAVE** end-to-end voice encryption (`davey`) out of the box through `songbird 0.6.1`.

### Architecture

```text
Discord User (/play, /skip, /queue, ...)
        │
        ▼
┌───────────────────────────────────────────────────────────┐
│  Poise + Serenity Gateway (crates/bot)                    │
│  - Slash command handlers (commands/*.rs)                 │
│  - Per-guild GuildState (single-source-of-truth queue)    │
└───────┬───────────────────────────────────┬───────────────┘
        │ Search / URL / Playlist           │ Voice join & enqueue
        ▼                                   ▼
┌───────────────────────┐       ┌───────────────────────────┐
│  ytm-engine           │       │  Songbird Voice Driver    │
│  - link::parse        │──────▶│  - handler.play_input()   │
│  - ytm::{search, ...} │Track  │  - YtmCompose (lazy!)     │
│  - WEB_REMIX InnerTube│       │    └─ create_async()      │
└───────────────────────┘       │       ├─ innertube resolve│
                                │       ├─ parallel range   │
                                │       │  buffer (stream)  │
                                │       ├─ TrackDecoder     │
                                │       └─ RawAdapter(sr,ch)│
                                │  - Opus encode + DAVE E2EE│
                                └───────────────────────────┘
                                            │
                                            ▼
                                 Discord Voice Channel (UDP)
```

1. **Slash commands** hit `poise` handlers in `crates/bot`, which parse URLs or search YouTube Music via `ytm-engine` (`WEB_REMIX` InnerTube API) and store lightweight track metadata in `GuildState`.
2. **Lazy resolution (`YtmCompose`)** implements `songbird::input::Compose`, resolving stream URLs only right before a track plays (`VISIONOS` Opus/AAC → `VISIONOS` HLS → `IOS_PRODUCER` fallback) so queued playlists respond instantly and stream URLs never expire mid-queue.
3. **Parallel range buffer & decode** downloads chunks concurrently into an in-memory `stream::Shared` buffer, decodes to `f32` PCM via `TrackDecoder` (`OpusSource`, `HlsSource`, or `Mp4Trim`), and feeds `songbird::input::RawAdapter` with the stream's exact sample rate and channel count.
4. **Songbird** handles resampling to 48 kHz, Opus encoding, and DAVE E2EE (`davey`) before sending audio over UDP.

## Features

- **Direct Discord VC playback:** Streams YouTube Music directly into your voice channel via slash commands.
- **Zero browser or Electron:** Single lightweight Rust binary with no Chromium, WebView, or external `yt-dlp` dependency.
- **Lazy playlist & album streaming:** Enqueues albums and long playlists immediately and resolves each track's audio stream on demand.
- **Rich URL & search support:** Accepts YouTube / YouTube Music URLs (tracks, albums, playlists, shorts, live links, `@handle` links) as well as text search queries (`/play` and interactive `/search`).
- **SponsorBlock skipping:** Automatically skips crowdsourced non-music segments (intros, sponsors, talking, skits) on music videos when enabled.
- **Autoplay radio & queue controls:** Keeps the music going with YouTube Music radio (`/radio`), loop modes (`off` / `track` / `queue`), `/shuffle`, `/skip [count]`, `/remove`, `/clear`, `/volume`, and idle auto-disconnect.
- **DAVE E2EE support:** Full Discord Audio & Video End-to-End Encryption via `songbird 0.6.1` (`davey`).
- **Cross-platform:** Builds and runs natively on Windows, Linux, and macOS.

## Discord Bot Setup

1. Open the [Discord Developer Portal](https://discord.com/developers/applications) and click **New Application**.
2. Navigate to the **Bot** tab in the sidebar:
   - Click **Reset Token** and copy your bot token (`DISCORD_TOKEN`) somewhere safe.
   - Under **Gateway Intents**, `ytm-cord` only requires the standard non-privileged **`Guilds`** and **`Guild Voice States`** intents (you do **not** need to enable privileged intents like `Message Content`).
3. Navigate to **OAuth2 › URL Generator**:
   - Under **Scopes**, check **`bot`** and **`applications.commands`**.
   - Under **Bot Permissions**, check **`Connect`** and **`Speak`** (plus **`View Channels`**, **`Send Messages`**, and **`Embed Links`** if you want "Now Playing" updates and errors posted in text channels).
4. Copy the generated URL at the bottom, open it in your browser, and invite the bot to your Discord server.

## Build & Run

### Prerequisites

Install the [Rust toolchain](https://rustup.rs/) (latest stable, supporting Rust 2024 edition), plus `libopus` and `pkg-config` for your platform:

<details open>
<summary><b>Windows (<code>x86_64-pc-windows-gnu</code> / MSYS2 UCRT64)</b></summary>

Install [MSYS2](https://www.msys2.org/), open the **MSYS2 UCRT64** shell, and install GCC, Opus, and `pkgconf`:

```sh
pacman -S mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-opus mingw-w64-ucrt-x86_64-pkgconf
```

Make sure `C:\msys64\ucrt64\bin` is on your `PATH` and the GNU Rust target is installed:

```powershell
rustup target add x86_64-pc-windows-gnu
rustup default stable-x86_64-pc-windows-gnu
```

> [!TIP]
> Alternatively, if you prefer building `libopus` from source without MSYS2 `opus`, install `cmake` and enable `opus2`'s `bundled` feature (`LIBOPUS_BUNDLED=1` / `features = ["bundled"]`).

</details>

<details>
<summary><b>Linux (Ubuntu / Debian)</b></summary>

```sh
sudo apt update
sudo apt install -y build-essential libopus-dev pkg-config
```

</details>

<details>
<summary><b>macOS</b></summary>

```sh
brew install opus pkg-config
```

</details>

### Clone, Configure & Launch

```sh
git clone https://github.com/HemantKumar822/ytm-cord.git
cd ytm-cord
cp .env.example .env
```

Edit `.env` to add your `DISCORD_TOKEN` (and optionally `DISCORD_GUILD_ID` for instant slash command registration during testing), then build and run:

```sh
cargo run --release
```

Or compile the release binary directly (`target/release/ytm-cord` on Linux/macOS, `target\release\ytm-cord.exe` on Windows):

```sh
cargo build --release
```

### Configuration (`.env`)

All environment variables mirror [`.env.example`](.env.example):

| Variable | Required | Default | Description |
| :--- | :--- | :--- | :--- |
| `DISCORD_TOKEN` | **Yes** | — | Discord Bot Token from the Developer Portal |
| `DISCORD_GUILD_ID` | No | Unset (global) | Guild ID for instant slash command registration during development; omit to register globally (may take up to 1 hour) |
| `DEFAULT_VOLUME` | No | `100` | Initial playback volume percentage (`0`–`150`) |
| `IDLE_TIMEOUT_SECS` | No | `300` | Seconds before auto-leaving an idle voice channel (`0` disables auto-leave) |
| `SPONSORBLOCK_ENABLED` | No | `true` | Skip non-music segments on music videos via SponsorBlock (`true` / `false`) |
| `YTM_DATA_DIR` | No | Unset | Directory for caching `ytmapi.json` (YouTube `visitor_data`) |
| `RUST_LOG` | No | `info,ytm_cord=debug` | Tracing log level filter |

## Slash Commands

| Command | Description |
| :--- | :--- |
| `/play <query_or_url>` | Parses a YouTube / YouTube Music URL or searches YTM (`search_songs`, falling back to `search_videos`), joins your voice channel, and enqueues the track, album, or playlist. |
| `/search <query>` | Searches the top 5 songs and displays an interactive Discord selector to pick which track to queue. |
| `/skip [count]` | Skips the current track (or skips `count` tracks ahead in the queue). |
| `/pause` | Pauses the currently playing track. |
| `/resume` | Resumes a paused track. |
| `/stop` | Clears the queue, stops playback, and leaves the voice channel. |
| `/queue [page]` | Displays the paginated guild queue with track durations, requesters, and loop mode. |
| `/nowplaying` | Shows the active track's title, artist, album, thumbnail, elapsed/total progress bar, and requester. |
| `/loop <off\|track\|queue>` | Sets the repeat mode for the server (`off`, `track`, or `queue`). |
| `/shuffle` | Shuffles all upcoming tracks in the server queue. |
| `/remove <position>` | Removes a single upcoming track at the given queue position. |
| `/clear` | Clears all upcoming tracks from the queue while keeping the current track playing. |
| `/volume <percent>` | Sets the server playback volume (`0–150%`) for active and upcoming tracks. |
| `/radio [enabled]` | Toggles YouTube Music autoplay radio when the queue finishes. |
| `/leave` | Cleanly disconnects the bot from the voice channel. |

## Notes

- **Anonymous playback in v1:** `ytm-cord` plays public songs, albums, playlists, and videos anonymously without a Google account. YouTube Music Premium-only, age-restricted, or private tracks are unsupported in v1 and report a clear message when encountered.
- **Unofficial client:** `ytm-cord` interacts with YouTube Music's unofficial InnerTube API; upstream YouTube changes may affect stream resolution or search behavior.
- **Workspace layout:**
  - `crates/ytm-engine` — Headless YouTube Music search, InnerTube resolution, parallel range downloader, SponsorBlock client, and Opus/HLS/MP4 audio decoders.
  - `crates/bot` — Discord bot binary (`ytm-cord`) built on `serenity`, `poise`, and `songbird`.

## Contributing

Bug reports, issues, and pull requests are welcome! Before opening a pull request, please verify that all CI checks pass locally:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

`ytm-cord` is licensed under the **GNU General Public License v3.0 (`GPL-3.0-only`)**. See [LICENSE](LICENSE) for the full license text.

## Acknowledgements

- **[`grapedjuice/ytm-rs`](https://github.com/grapedjuice/ytm-rs)** — `crates/ytm-engine` is derived from and adapted from `ytm-rs` (InnerTube API client, URL/link parser, parallel range downloader, and Opus/HLS/MP4 decoders), under `GPL-3.0-only`.
- **[`serenity`](https://github.com/serenity-rs/serenity)**, **[`poise`](https://github.com/serenity-rs/poise)**, and **[`songbird`](https://github.com/serenity-rs/songbird)** — Discord gateway, slash command framework, and voice driver with DAVE E2EE (`davey`).
- See [CREDITS.md](CREDITS.md) for the full list of upstream crates and services (`symphonia`, `rodio`, `rusty-opus`, `mpeg2ts-reader`, and [SponsorBlock](https://sponsor.ajay.app/)).
