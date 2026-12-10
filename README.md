<div align="center">
  <img src="assets/icon/icon.png" alt="ytm-cord logo" width="88">
  <h1>ytm-cord</h1>
  <p><strong>A native Windows tray &amp; headless Rust Discord music bot powered by YouTube Music and Songbird with DAVE E2EE.</strong></p>

  <p>
    <a href="https://hemantkumar822.github.io/ytm-cord/"><strong>Website</strong></a> ·
    <a href="https://github.com/HemantKumar822/ytm-cord/releases/latest"><strong>Download Latest Release</strong></a> ·
    <a href="https://github.com/HemantKumar822/ytm-cord"><strong>GitHub</strong></a>
  </p>

  <p>
    <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-edition%202024-dea584?style=flat-square&logo=rust&logoColor=white" alt="Rust Edition 2024"></a>
    <a href="https://github.com/serenity-rs/songbird"><img src="https://img.shields.io/badge/Songbird-0.6.1%20%2B%20DAVE%20E2EE-5865f2?style=flat-square&logo=discord&logoColor=white" alt="Songbird + DAVE E2EE"></a>
    <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-2b2d31?style=flat-square" alt="Platforms: Windows, Linux, macOS">
    <a href="LICENSE"><img src="https://img.shields.io/github/license/HemantKumar822/ytm-cord?style=flat-square&color=2b2d31" alt="License: GPL-3.0"></a>
    <a href="https://github.com/HemantKumar822/ytm-cord/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/HemantKumar822/ytm-cord/ci.yml?branch=main&style=flat-square&label=CI" alt="GitHub CI"></a>
  </p>

  <p>
    <a href="#quick-start">Quick Start</a> ·
    <a href="#features">Features</a> ·
    <a href="#slash-commands">Slash Commands</a> ·
    <a href="#configuration-and-cli-reference">Configuration &amp; CLI</a> ·
    <a href="#architecture">Architecture</a> ·
    <a href="#building-from-source">Build from Source</a> ·
    <a href="#security-and-privacy">Security &amp; Privacy</a> ·
    <a href="#acknowledgements">Credits</a>
  </p>
</div>

---

## Contents

- [Quick Start](#quick-start)
- [Features](#features)
- [Slash Commands](#slash-commands)
- [Configuration and CLI Reference](#configuration-and-cli-reference)
- [Architecture](#architecture)
- [Building from Source](#building-from-source)
- [Security and Privacy](#security-and-privacy)
- [Contributing](#contributing)
- [License](#license)
- [Acknowledgements](#acknowledgements)

---

## Quick Start

No coding or Rust toolchain required. Pre-built binaries for Windows, Linux, and macOS are published on [GitHub Releases](https://github.com/HemantKumar822/ytm-cord/releases/latest).

| Platform | Download | Notes |
| :--- | :--- | :--- |
| Windows Installer (Recommended) | `ytm-cord-setup-x86_64.exe` | Inno Setup wizard bundling `ytm-cord.exe` + `WebView2Loader.dll`, Start Menu shortcut, optional auto-start, uninstaller |
| Windows Portable (x86_64) | `ytm-cord-windows-x86_64.zip` | Extract-and-run portable archive (`ytm-cord.exe` + `WebView2Loader.dll`; `libopus` statically linked, no MSYS2 needed) |
| Linux (x86_64) | `ytm-cord-linux-x86_64` | Headless CLI binary (requires `libopus` on the host: `libopus0` / `libopus-dev`) |
| macOS (Apple Silicon) | `ytm-cord-macos-arm64` | Headless CLI binary (requires `opus` via Homebrew: `brew install opus`) |

### 1. Run the Windows Installer

Download and run **`ytm-cord-setup-x86_64.exe`** from the [latest release](https://github.com/HemantKumar822/ytm-cord/releases/latest). The installer sets up `ytm-cord` cleanly per-user (no admin prompt required), optionally enables Windows login auto-start, and launches the app with zero console window.

### 2. Configure & Invite in the Native Control Window

When `ytm-cord` starts without a configured `DISCORD_TOKEN` (missing, blank, or still set to `your_discord_bot_token_here`), it opens a 4-step guided **Control & Setup** desktop window (one screen at a time) and places `ytm-cord` in your Windows System Tray:

1. **Step 1 — Bot Token:** Open the [Discord Developer Portal](https://discord.com/developers/applications), create an app, ensure **Guild Install** is enabled under **Installation**, copy your Bot Token under **Bot**, paste it, and click **Verify Token & Continue**.
2. **Step 2 — Invite Bot to Your Server:** Click **Invite Bot to Server**, pick **Add to Server** -> select your server *(do **not** choose "Add to My Apps" / User Install, or Discord commands will show up without adding the bot as a server member and fail with `can only be used inside a server`)*. Watch the live Server Radar turn green as soon as the bot joins.
3. **Step 3 — Preferences:** Set default volume, idle timeout, SponsorBlock, and optional Windows login auto-start, then click **Save & Start Live Bot**.
4. **Step 4 — Live Running Dashboard & Logs:** Monitor connected server names and simplified real-time activity logs, then click **Minimize to Tray**. Right-click the tray icon anytime to reopen **Running & Logs**, adjust settings, restart, or quit.

*(On Linux/macOS—or when running with `--cli`—`ytm-cord` falls back to a local `127.0.0.1` setup wizard in your browser.)*

### 3. Play audio in Discord

Join a voice channel in your server and run `/play <song name or YouTube URL>`.

---

## Features

| Area | Capability |
| :--- | :--- |
| **Headless Voice Playback** | Streams YouTube Music directly into Discord voice channels through `serenity`, `poise`, and `songbird` with no Electron, Chromium, WebView, or `yt-dlp` subprocesses. |
| **Discord DAVE E2EE** | Supports Discord Audio & Video End-to-End Encryption (`davey`) out of the box via `songbird 0.6.1`. |
| **Pure-Rust Decode & Buffering** | Uses parallel HTTP range workers into an in-memory buffer and decodes Opus, MP4/AAC, and MPEG-TS HLS streams via `symphonia`, `rusty-opus`, `rodio`, and `mpeg2ts-reader`. |
| **Lazy Queue Resolution** | Queues albums and playlists immediately (`YtmCompose`) and resolves stream URLs right before playback (`VISIONOS` Opus/AAC -> `VISIONOS` HLS -> `IOS_PRODUCER` fallback) so links do not expire mid-queue. |
| **Search & Link Parsing** | Handles song searches, interactive top-5 picking (`/search`), YouTube / YouTube Music watch URLs, `youtu.be` links, albums, playlists, shorts, live links, and `@handle` URLs. |
| **SponsorBlock Skipping** | Skips crowdsourced non-music segments (intros, sponsors, talking, skits) on music videos when `SPONSORBLOCK_ENABLED=true`. |
| **Queue & Autoplay Radio** | Includes `/radio` autoplay when the queue ends, `/loop` (`off`, `track`, `queue`), `/shuffle`, `/skip [count]`, `/remove`, `/clear`, `/volume` (`0–150%`), and configurable idle disconnect. |
| **Desktop Tray & Native Control Window** | Windows release builds run with zero console window (`windows_subsystem = "windows"`), live in the System Tray (`tray-icon`), and provide a native `tao`/`wry` Setup & Settings window (`--setup`, `--autostart-on`). |

---

## Slash Commands

All 15 slash commands run inside guild text channels. Playback and queue controls verify that you are in the same voice channel when the bot is already connected.

| Command | Arguments | Description |
| :--- | :--- | :--- |
| `/play` | `<query>` | Parses a YouTube / YouTube Music URL or searches YTM (`search_songs`, falling back to `search_videos`), joins your voice channel, and enqueues the track, album, playlist, or artist top songs. |
| `/search` | `<query>` | Searches the top 5 tracks and opens an interactive Discord select menu with a Cancel button (60-second timeout). |
| `/skip` | `[count]` | Skips the current track, or skips `count` tracks ahead in the queue (minimum `1`, default `1`). |
| `/pause` | — | Pauses the currently playing track. |
| `/resume` | — | Resumes a paused track. |
| `/stop` | — | Stops playback, clears the upcoming queue, and disconnects from the voice channel. |
| `/leave` | — | Cleanly disconnects the bot from the voice channel. |
| `/volume` | `<percent>` | Sets the server playback volume (`0–150%`) for active and upcoming tracks. |
| `/radio` | `[enabled]` | Enables or disables YouTube Music autoplay radio when the queue finishes (omit argument to toggle). |
| `/queue` | `[page]` | Displays the currently playing track and paginated upcoming queue (10 tracks per page) with loop, radio, and volume status. |
| `/nowplaying` | — | Displays the active track's title, artist, album, thumbnail, live progress bar, loop/radio state, and requester. |
| `/loop` | `<mode>` | Sets the server repeat mode (`off`, `track`, or `queue`). |
| `/shuffle` | — | Shuffles all upcoming tracks in the queue (requires at least 2 upcoming tracks). |
| `/remove` | `<position>` | Removes a single upcoming track at its 1-based queue position. |
| `/clear` | — | Clears all upcoming tracks from the queue while keeping the current track playing. |

---

## Configuration and CLI Reference

### CLI Flags

Run `ytm-cord --help` to see all supported flags:

| Flag | Behavior |
| :--- | :--- |
| `--setup` | Open the native Control & Setup window (or local `127.0.0.1` setup wizard in `--cli` / Unix mode) to configure or update `.env`. |
| `--autostart-on` | Register silent background auto-start on Windows login (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` -> `ytm-cord` = `"<exe_path>" --background` via `reg.exe`). |
| `--autostart-off` | Remove the `ytm-cord` auto-start entry from Windows login. |
| `--background` | Start silently in the Windows system tray (detaching any console) and write logs to `ytm-cord.log`. |
| `--cli` | Run in terminal/CLI mode without the desktop system tray or native setup window. |
| `-h`, `--help` | Print help information and exit. |
| `-V`, `--version` | Print version information (`ytm-cord 0.2.2`) and exit. |

### Environment Variables (`.env`)

`ytm-cord` looks for `.env` next to the running executable first, then falls back to the current working directory. All variables mirror [`.env.example`](.env.example):

| Variable | Required | Default | Description |
| :--- | :--- | :--- | :--- |
| `DISCORD_TOKEN` | **Yes** | — | Discord Bot Token from the Discord Developer Portal. |
| `DISCORD_GUILD_ID` | No | Unset (global) | Non-zero guild ID for instant slash command registration during development; omit to register globally (may take up to 1 hour to propagate). |
| `DEFAULT_VOLUME` | No | `100` | Initial server playback volume percentage (`0`–`150`). |
| `IDLE_TIMEOUT_SECS` | No | `300` | Seconds before leaving an empty or idle voice channel (`0` disables auto-leave). |
| `SPONSORBLOCK_ENABLED` | No | `true` | Skip non-music segments on music videos via SponsorBlock (`true` / `false`). |
| `YTM_DATA_DIR` | No | Unset | Directory for caching `ytmapi.json` (`visitor_data`) and storing `ytm-cord.log` in `--background` mode. |
| `RUST_LOG` | No | `info,ytm_cord=debug` | `tracing_subscriber` log level filter. |

### Manual Discord Developer Portal Setup

If you configure `.env` manually instead of using the setup wizard:

1. Open the [Discord Developer Portal](https://discord.com/developers/applications) and create a **New Application**.
2. Open the **Bot** tab, generate/reset a token, and copy it into `DISCORD_TOKEN` in `.env`.
   - Under **Gateway Intents**, `ytm-cord` only uses the standard non-privileged **`Guilds`** and **`Guild Voice States`** intents. Privileged intents such as `Message Content` are not required.
3. Open **OAuth2 > URL Generator**:
   - **Scopes:** `bot` and `applications.commands`.
   - **Bot Permissions:** `Connect` and `Speak` (plus `View Channels`, `Send Messages`, and `Embed Links` for text embeds and error replies — combined permission integer `3147776`).
4. Open the generated URL in your browser to invite the bot to your server.

---

## Architecture

Most self-hosted Discord music bots wrap Electron, run a headless browser, or shell out to `yt-dlp`. `ytm-cord` extracts the audio-streaming core of [`grapedjuice/ytm-rs`](https://github.com/grapedjuice/ytm-rs) into a headless library crate (`crates/ytm-engine`) and connects it directly to Discord voice channels in `crates/bot`.

```text
Discord User (/play, /skip, /queue, ...)
        |
        v
+-----------------------------------------------------------+
|  Poise + Serenity Gateway (crates/bot)                    |
|  - Slash command handlers (commands/*.rs)                 |
|  - Per-guild GuildState (single-source-of-truth queue)    |
+-------+-----------------------------------+---------------+
        | Search / URL / Playlist           | Voice join & enqueue
        v                                   v
+-----------------------+       +---------------------------+
|  ytm-engine           |       |  Songbird Voice Driver    |
|  - link::parse        |------>|  - handler.play_input()   |
|  - ytm::{search, ...} | Track |  - YtmCompose (lazy)      |
|  - WEB_REMIX InnerTube|       |    +- create_async()      |
+-----------------------+       |       +- innertube resolve|
                                |       +- parallel range   |
                                |       |  buffer (stream)  |
                                |       +- TrackDecoder     |
                                |       +- RawAdapter(sr,ch)|
                                |  - Opus encode + DAVE E2EE|
                                +---------------------------+
                                            |
                                            v
                                 Discord Voice Channel (UDP)
```

1. **Gateway and commands (`crates/bot`):** `poise` handlers parse URLs or query `ytm-engine` (`WEB_REMIX` InnerTube API) and store lightweight track metadata in `GuildState`.
2. **Lazy stream resolution (`YtmCompose`):** Implements `songbird::input::Compose`, resolving audio URLs only when a track starts (`VISIONOS` Opus/AAC -> `VISIONOS` HLS -> `IOS_PRODUCER` fallback) so playlists enqueue immediately without expiring stream URLs.
3. **Parallel range buffering and decode (`crates/ytm-engine`):** Fetches audio chunks concurrently into `stream::Shared`, decodes to `f32` PCM with `TrackDecoder` (`OpusSource`, `HlsSource`, or `Mp4Trim`), and feeds `songbird::input::RawAdapter`.
4. **Voice transport:** Songbird resamples to 48 kHz, encodes to Opus, and encrypts voice frames with DAVE E2EE (`davey`).

### Workspace Layout

- `crates/ytm-engine` — Headless YouTube Music search, InnerTube resolution, URL parser, parallel range downloader, SponsorBlock client, and Opus/HLS/MP4 audio decoders.
- `crates/bot` — Discord bot binary (`ytm-cord`) with `serenity`, `poise`, `songbird`, native Windows tray & setup window (`desktop_app.rs`, `setup.rs`, `setup.html`), and Windows auto-start (`autostart.rs`).
- `installer/ytm-cord.iss` — Inno Setup script producing `ytm-cord-setup-x86_64.exe` with embedded `assets/icon/icon.ico`.

---

## Building from Source

### Prerequisites

Install the [Rust toolchain](https://rustup.rs/) (latest stable supporting Rust 2024 edition), `libopus`, and `pkg-config` for your platform:

#### Windows (`x86_64-pc-windows-gnu` via MSYS2 UCRT64)

Install [MSYS2](https://www.msys2.org/), open the **MSYS2 UCRT64** shell, and install GCC, Opus, and `pkgconf`:

```sh
pacman -S mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-opus mingw-w64-ucrt-x86_64-pkgconf
```

Add `C:\msys64\ucrt64\bin` to your `PATH` and select the GNU Rust target:

```powershell
rustup target add x86_64-pc-windows-gnu
rustup default stable-x86_64-pc-windows-gnu
```

`libopus_sys` probes `pkg-config` statically (`libopus.a`), producing a standalone `ytm-cord.exe` with no MSYS2 runtime DLL dependencies. Alternatively, if you prefer compiling `libopus` from CMake without MSYS2 `opus`, install `cmake` and enable `opus2`'s `bundled` feature.

#### Linux (Ubuntu / Debian)

```sh
sudo apt update
sudo apt install -y build-essential libopus-dev pkg-config
```

#### macOS

```sh
brew install opus pkg-config
```

### Clone, Configure, and Run

```sh
git clone https://github.com/HemantKumar822/ytm-cord.git
cd ytm-cord
cp .env.example .env
```

Add your `DISCORD_TOKEN` to `.env` (or leave `.env` unconfigured to launch the browser setup wizard on first run), then build and start:

```sh
cargo run --release
```

To compile only the release binary (`target/release/ytm-cord.exe` on Windows, `target/release/ytm-cord` on Linux/macOS):

```sh
cargo build --release -p ytm-cord
```

---

## Security and Privacy

- **Credentials stay local:** `.env` (and `.env.*`, `ytmapi.json`, `*.log`, `*.pem`, `*.key`, `*.secret`) are excluded in `.gitignore`. Repository CI includes a `secret-hygiene` job to catch accidental token or local-path commits.
- **Native Windows Setup IPC (plus loopback fallback):** On Windows, the Setup & Settings window communicates directly with the local Rust process via `wry` IPC (no HTTP port opened) and validates your token directly against `https://discord.com/api/v10/applications/@me`. In CLI/Unix mode, the fallback setup server binds strictly to `127.0.0.1:0`.
- **Anonymous YouTube Music playback (v1):** `ytm-cord` plays public songs, albums, playlists, and videos anonymously without signing into a Google account. YouTube Music Premium-only, age-restricted, and private tracks are unsupported in v1 and report an error message when encountered.
- **Unofficial API notice:** `ytm-cord` uses YouTube Music's unofficial InnerTube API; upstream YouTube changes may affect search or stream resolution.

---

## Contributing

Bug reports, issues, and pull requests are welcome. Before opening a pull request, run the workspace checks locally:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## License

`ytm-cord` is licensed under the **GNU General Public License v3.0 (`GPL-3.0-only`)**. See [LICENSE](LICENSE) for the full license text.

---

## Acknowledgements

- **[`grapedjuice/ytm-rs`](https://github.com/grapedjuice/ytm-rs)** — `crates/ytm-engine` is derived and adapted from `ytm-rs` (InnerTube API client, URL/link parser, parallel range downloader, and Opus/HLS/MP4 decoders) under `GPL-3.0-only`.
- **[`serenity`](https://github.com/serenity-rs/serenity)**, **[`poise`](https://github.com/serenity-rs/poise)**, and **[`songbird`](https://github.com/serenity-rs/songbird)** — Discord gateway, slash command framework, and voice driver with DAVE E2EE (`davey`).
- See [CREDITS.md](CREDITS.md) for the full list of upstream crates and services (`symphonia`, `rodio`, `rusty-opus`, `mpeg2ts-reader`, and [SponsorBlock](https://sponsor.ajay.app/)).
