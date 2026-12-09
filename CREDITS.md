# Credits & Attributions

`ytm-cord` is licensed under the **GNU General Public License v3.0 (`GPL-3.0-only`)**. See [LICENSE](LICENSE) for the full license text.

## Upstream Project

The YouTube Music InnerTube API client, URL/link parser, parallel range downloader, and Opus/HLS audio decoders in `crates/ytm-engine` are derived from and adapted from:

- **[`grapedjuice/ytm-rs`](https://github.com/grapedjuice/ytm-rs)** — Native YouTube Music desktop client written in Rust (licensed under `GPL-3.0-only`).

Every file in `crates/ytm-engine` adapted from `ytm-rs` retains attribution to `grapedjuice/ytm-rs` and is distributed under `GPL-3.0-only`.

## Key Rust Crates

- **[`serenity`](https://github.com/serenity-rs/serenity)** — Discord API library
- **[`poise`](https://github.com/serenity-rs/poise)** — Discord slash command framework
- **[`songbird`](https://github.com/serenity-rs/songbird)** — Discord voice gateway, audio mixer, and DAVE E2EE (`davey`)
- **[`symphonia`](https://github.com/pdeljanov/Symphonia)** — Pure-Rust media container demuxing & AAC decoding
- **[`rodio`](https://github.com/RustAudio/rodio)** — Audio decoding pipeline (`Mp4Trim` / MP4/AAC)
- **[`rusty-opus`](https://github.com/rust-av/opus-rs)** — Pure-Rust Opus decoder
- **[`mpeg2ts-reader`](https://github.com/dholroyd/mpeg2ts-reader)** — MPEG-TS demultiplexer for HLS audio streams
- **[SponsorBlock](https://sponsor.ajay.app/)** — Optional crowdsourced non-music segment skipping for music videos
