# `ytm-cord` — Architecture & Design Specification

**Date:** 2026-12-09  
**Status:** Draft for Review  
**License:** `GPL-3.0-only` (derived from and attributing [`grapedjuice/ytm-rs`](https://github.com/grapedjuice/ytm-rs))  
**Repository Name:** `HemantKumar822/ytm-cord`

---

## 1. Purpose & Goals

`ytm-cord` is a lightweight, standalone, headless Discord music bot written in Rust. It runs locally on the user's machine (or any host) and plays YouTube Music audio directly inside Discord voice channels—controlled via Discord slash commands—without running a web browser, Electron, or screen/audio-sharing workarounds, and without interfering with the user's personal `ytm-rs` desktop app.

### Success Criteria
1. **Zero desktop/GUI bloat:** Extracts only YouTube Music API, link parsing, parallel streaming, and audio decoding from `ytm-rs`. No `egui`, `eframe`, `wgpu`, `openh264`, `wry`, `tao`, `tray-icon`, `cpal`, `airplay`, or `chromecast`.
2. **Native Discord voice + DAVE E2EE:** Connects to Discord voice channels using `serenity 0.12` + `poise 0.6` + `songbird 0.6.1` (with `davey` DAVE protocol support).
3. **Resilient anonymous YouTube Music playback:** Supports search queries and pasted YouTube / YouTube Music URLs (tracks, albums, playlists, shorts, live links, `@handle` resolution) via `ytm-rs`'s `WEB_REMIX` InnerTube API + `VISIONOS` / `IOS_PRODUCER` / `HLS` anonymous audio resolution.
4. **Clean open-source engineering:** 2-crate Cargo workspace (`ytm-engine` + `bot`), `upstream` git remote pointing to `grapedjuice/ytm-rs` for inspecting future YouTube API fixes, unit tests, GitHub Actions CI (`fmt`, `clippy`, `test`), and a polished `README.md`.

### Explicit Non-Goals (YAGNI for v1)
- No Google account login / webview / Windows Credential Manager (`login.rs`, `vault.rs`, `webmusic.rs`, `jsc.rs`, `ytdlp.rs` are excluded from v1). Public songs, albums, playlists, and videos play anonymously; Music Premium-only or age-restricted tracks are clearly reported as unsupported in v1.
- No desktop UI, Rich Presence, Last.fm/ListenBrainz scrobbling, local file downloads, or Listen Together jams.
- No custom audio DSP UI (EQ/reverb/tempo); Songbird handles volume and mixing natively.

---

## 2. Repository & Version-Control Strategy

Rather than cluttering a public fork's `main` branch with 80+ deleted GUI/AirPlay/video files, `ytm-cord` will be created as a clean, public open-source repository **`HemantKumar822/ytm-cord`** (`GPL-3.0-only`) with:
- Full `GPL-3.0-only` license, `NOTICE`/`CREDITS.md`, and prominent attribution to [`grapedjuice/ytm-rs`](https://github.com/grapedjuice/ytm-rs) on every adapted file and in `README.md`.
- `grapedjuice/ytm-rs` configured as an `upstream` git remote (`git remote add upstream https://github.com/grapedjuice/ytm-rs.git`) so InnerTube/stream fixes upstream can be fetched and inspected cleanly.
- Standard open-source layout:
  - `.github/workflows/ci.yml` (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`)
  - `Cargo.toml` (workspace root)
  - `crates/ytm-engine/` (headless YTM search + stream library)
  - `crates/bot/` (Discord bot binary `ytm-cord`)
  - `.env.example`, `.gitignore`, `LICENSE`, `CREDITS.md`, `README.md`

---

## 3. Reverse-Engineered Cut Line (`ytm-rs` -> `ytm-engine`)

Based on symbol- and import-level analysis of `grapedjuice/ytm-rs`:

### 3.1 Modules Adapted into `crates/ytm-engine`

| Source in `ytm-rs` | Role in `ytm-engine` | Decoupling Required |
| :--- | :--- | :--- |
| `src/model.rs` | `Track`, `Link`, `Thumb`, `Target`, `Card`, `Collection` | Remove `Thumb::square_uv` (`egui::Rect`). Move `Collection` & small pure types from `backend.rs` here. |
| `src/link.rs` | URL & ID parser (`watch`, `youtu.be`, `playlist`, `browse`, `shorts`, `@handle`) | Remove `pasted(&[egui::Event])` and `deeplink::parse` (jam links). |
| `src/locale.rs` | `Locale`, `ENGLISH`, language/country codes | Remove `i18n::content_language_name` call; keep static locale table. |
| `src/ytmapi.rs` | Anonymous `WEB_REMIX` InnerTube client, `visitor_data`, `Api::call` | Remove `crate::tr!`, `proxy.rs` (`wry`), `vault.rs`/`Session` (`account` stays `None` for v1), inline `unix_ms`/`unix_secs` helpers, accept a plain `reqwest::Client`. |
| `src/ytm.rs` | Search (`search_songs_page`, `search_videos_page`), `album`, `playlist`, `playlist_start`, `playlist_more`, `song`, `resolve`, `radio` | Point `Collection` / `PlaylistSort` imports to `model.rs`; drop signed-in-only helpers (`LIKE_GAP`, `server_queue`, `library`). |
| `src/innertube.rs` | Anonymous `VISIONOS` (`audio_stream`, `hls_audio`), `IOS_PRODUCER` (`ios_producer_audio_stream`), `ANDROID_VR` (`album_queue`) | Already decoupled (only uses `locale::ENGLISH` and `&reqwest::Client`). |
| `src/stream.rs` | `Shared`, `StreamReader`, `download`, `decoder` -> `TrackDecoder`, `Mp4Trim` | Inline the 3 pure MP4 box-parsing helpers (`be32`, `be64`, `find` from `video.rs`) so `openh264`/`egui` are never imported; accept `&reqwest::Client` directly instead of `crate::proxy::http()`. |
| `src/opus.rs` | `OpusSource` (WebM/Ogg Opus via `symphonia` + pure-Rust `rusty-opus`) | Self-contained (`stream::StreamReader` only). |
| `src/hls.rs` + `src/hls/transport.rs` | `HlsSource` + MPEG-TS ADTS unpacker | Self-contained (`stream::StreamReader` only). |
| `src/sponsorblock.rs` | Optional SponsorBlock skip-segment fetcher (`segments()`) | Zero internal dependencies; pure `reqwest` + `sha2`. |

### 3.2 Excluded Modules
All UI (`src/ui/*`), rendering (`wgpu`, `shader.rs`, `art.rs`, `backdrop.rs`, `canvas.rs`, `renderer.rs`), video (`video.rs` / `openh264`), webview auth (`login.rs`, `turnstile.rs`, `vault.rs`), desktop OS integration (`tray.rs`, `hotkeys.rs`, `awake.rs`, `autostart.rs`, `macos.rs`, `rtss.rs`, `notify.rs`), casting (`airplay*`, `chromecast.rs`, `destination.rs`), audio device playback (`audio.rs` `Output`/`Bridge`/`cpal`), and desktop extras (`recognize/`, `downloads.rs`, `lastfm.rs`, `listenbrainz.rs`, `discord.rs`, `remote.rs`, `update.rs`, `i18n.rs`) are excluded.

---

## 4. System Architecture & Data Flow (`crates/bot`)

```
Discord User (/play, /skip, /queue, ...)
        │
        ▼
┌───────────────────────────────────────────────────────────┐
│  Poise + Serenity Gateway (crates/bot)                    │
│  - Slash command handlers (commands/*.rs)                 │
│  - Per-guild GuildState map (queue metadata, loop, radio) │
└───────┬───────────────────────────────────┬───────────────┘
        │ Search / URL / Playlist           │ Voice join & enqueue
        ▼                                   ▼
┌───────────────────────┐       ┌───────────────────────────┐
│  ytm-engine           │       │  Songbird Voice Driver    │
│  - link::parse        │──────▶│  - handler.play_input()   │
│  - ytm::{search, ...} │Track  │  - YtmCompose (lazy!)     │
└───────────────────────┘       │    └─ create_async()      │
                                │       ├─ innertube resolve│
                                │       ├─ stream::download │
                                │       ├─ TrackDecoder     │
                                │       └─ RawAdapter(sr,ch)│
                                │  - Opus encode + DAVE E2EE│
                                └───────────────────────────┘
                                            │
                                            ▼
                                 Discord Voice Channel (UDP)
```

### 4.1 Lazy Streaming Audio Bridge (`audio_bridge.rs`)
Resolving all stream URLs when a user queues a 50-track playlist would cause slow command responses and expired `googlevideo.com` URLs before later tracks play.

Instead, we implement `songbird::input::Compose` as `YtmCompose`:
1. Command handlers store lightweight `QueuedTrack { track: Track, requester: UserId, start_at: Option<Duration> }` metadata in `GuildState::queue`. When playback starts for a track, the bot calls `handler.play_input(YtmCompose::new(...).into())` (returning a single `TrackHandle` with `TrackEvent::End` and `TrackEvent::Error` listeners attached).
2. Just before Songbird starts (or preloads) a track, Songbird invokes `YtmCompose::create_async(&mut self)`:
   - Resolves the stream with anonymous fallback order:
     1. `innertube::audio_stream` (`VISIONOS` Opus itag `251` -> AAC `140`/`139`)
     2. On 403/1 MiB throttle or refusal: `innertube::hls_audio` (`VISIONOS` HLS itag `234`)
     3. On Kids/refused fallback: `innertube::ios_producer_audio_stream` (`IOS_PRODUCER`)
   - Starts `stream::download` (4 concurrent range workers, 64 KiB first block, 256 KiB subsequent blocks) into `Arc<stream::Shared>`.
   - Builds `stream::decoder(shared, seekable)` (`TrackDecoder`: `OpusSource`, `HlsSource`, or `Mp4Trim<rodio::Decoder>`), optionally seeking to `start_at` (or skipping SponsorBlock intro segments if enabled).
   - Wraps `TrackDecoder` in `DecoderByteStream` (`std::io::Read + Seek + MediaSource`) yielding little-endian `f32` PCM bytes, then wraps it in `songbird::input::RawAdapter::new(stream, sample_rate, channels)`.
   - Returns `AudioStream { input: Box::new(raw_adapter), hint: None }`.
3. Songbird's `RawReader` + Mixer automatically handles resampling (e.g., 44.1 kHz AAC/HLS -> 48 kHz, mono -> stereo), Opus encoding via `opus2`, and mandatory DAVE E2EE via `davey`.

### 4.2 Per-Guild State & Single-Source-of-Truth Queue (`state.rs`)
- `BotData` holds:
  - `api: Arc<ytm_engine::Api>` (shared HTTP client + cached `visitor_data`)
  - `guilds: DashMap<GuildId, Arc<Mutex<GuildState>>>`
  - `config: BotConfig`
- `GuildState` is the **single source of truth** for the guild's playback queue (avoiding dual-queue desync with Songbird's internal queue):
  - `queue: VecDeque<QueuedTrack>` (upcoming tracks; `/shuffle`, `/remove`, `/clear`, `/skip N`, and `/loop` all mutate this single `VecDeque`)
  - `current: Option<ActiveTrack>` (`QueuedTrack` + `TrackHandle` + `started_at`)
  - `loop_mode: LoopMode` (`Off | Track | Queue`)
  - `autoplay_radio: bool`
  - `volume: f32` (default `1.0`)
  - `text_channel: Option<ChannelId>` (for "Now Playing" updates / errors)
- **Track lifecycle events:** Songbird `TrackEvent::End` handler advances `GuildState`:
  - Re-queues `current` (to front if `LoopMode::Track`, or back if `LoopMode::Queue`), unless skipped manually.
  - Pops the next `QueuedTrack` and starts it via `handler.play_input(YtmCompose::new(...).into())`.
  - If queue becomes empty and `autoplay_radio` is enabled, fetches related tracks via `ytm::radio` and enqueues the next track.
  - If still empty, starts an idle disconnect timer (`IDLE_TIMEOUT_SECS`, default `300`s) that leaves the voice channel if nothing new is queued.

### 4.3 Slash Commands (`commands/`)
| Command | Behavior |
| :--- | :--- |
| `/play <query_or_url>` | Parses YouTube / YTM URL or searches YTM (`search_songs` fallback `search_videos`), joins caller's VC, enqueues track or playlist/album, responds with embed. |
| `/search <query>` | Searches top 5 songs and displays interactive Discord select menu / buttons to pick which track to queue. |
| `/skip [count]` | Drops `count - 1` upcoming tracks from `GuildState::queue` and calls `current.handle.stop()` (triggering `TrackEvent::End` to advance). |
| `/pause` / `/resume` | Pauses or resumes the active `TrackHandle`. |
| `/stop` | Clears `GuildState::queue`, stops active `TrackHandle`, leaves voice channel. |
| `/queue [page]` | Displays paginated queue embed with durations, requesters, and loop mode. |
| `/nowplaying` | Shows current track title, artist, album, thumbnail, elapsed/total progress bar, and requester. |
| `/loop <off\|track\|queue>` | Sets repeat mode for the guild. |
| `/shuffle` | Shuffles upcoming tracks in `GuildState::queue`. |
| `/remove <position>` / `/clear` | Removes a single queued track or clears upcoming tracks. |
| `/volume <percent>` | Adjusts guild playback volume (`0–150%`) on active/future tracks. |
| `/radio [enabled]` | Toggles YouTube Music autoplay radio when queue finishes. |
| `/leave` | Disconnects bot from voice channel cleanly. |

---

## 5. Configuration, Error Handling & Build Constraints

### 5.1 Configuration (`.env` / Environment Variables)
- `DISCORD_TOKEN` (required): Discord Bot Token.
- `DISCORD_GUILD_ID` (optional): If set, registers slash commands instantly to that guild for fast local testing; otherwise registers globally.
- `DEFAULT_VOLUME` (optional, default `100`): Initial volume percent (`0–150`).
- `IDLE_TIMEOUT_SECS` (optional, default `300`): Auto-leave voice channel timeout (`0` disables).
- `SPONSORBLOCK_ENABLED` (optional, default `true`): Skip non-music segments on music videos when `Track::has_video()` is true.
- `YTM_DATA_DIR` (optional): Cache directory for `ytmapi.json` (`visitor_data`).
- `RUST_LOG` (optional, default `info,ytm_cord=debug`).

### 5.2 Windows Toolchain & `libopus_sys` Constraint
- Local Rust toolchain is `x86_64-pc-windows-gnu` with MSYS2 `gcc` at `C:\msys64\ucrt64\bin\gcc.exe`, and `cmake` / `pkg-config` are not currently in `PATH`.
- `songbird 0.6.1` pulls `opus2 0.4.0` -> `libopus_sys 0.3.2`, whose `build.rs` requires either:
  1. `cmake` + `opus2` `bundled` feature (`LIBOPUS_BUNDLED=1` / `features = ["bundled"]`), **or**
  2. MSYS2 `mingw-w64-ucrt-x86_64-opus` + `pkg-config` (or `OPUS_LIB_DIR=C:\msys64\ucrt64`).
- During implementation setup, we will verify `libopus_sys` linking cleanly on this Windows machine (and document the one-line Windows prerequisite in `README.md` and CI).

### 5.3 Error Handling
- User-facing errors (not in a voice channel, missing Connect/Speak permissions, invalid URL, age-restricted/Premium-only track) return clean ephemeral or embed error messages without panicking.
- `TrackEvent::Error` logs the failure, notifies `text_channel`, and advances to the next queued track cleanly.
- `panic = "unwind"` in release profile (matching `ytm-rs`) so one malformed stream never crashes the bot process.

---

## 6. Testing Strategy

1. **Unit tests in `crates/ytm-engine`:**
   - Port `link.rs` URL parsing test suite (100% offline, deterministic).
   - Add parsing tests for `model.rs`, `innertube` response format selection (`audio_format` original vs dubbed, `loudness`), and `stream.rs` MP4 `elst` box trimming (`be32`/`be64`/`find`).
2. **Unit tests in `crates/bot`:**
   - `DecoderByteStream` PCM byte-framing & `MediaSource` tests using a synthetic `rodio::Source` (verifying sample rate, channel count, and little-endian `f32` byte layout matching Songbird `RawReader`).
   - `GuildState` queue manipulation tests (enqueue, skip-N, remove, shuffle, loop `Off`/`Track`/`Queue`).
3. **CI & Verification Gates:**
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - Live smoke run against Discord gateway + voice channel on your server.
