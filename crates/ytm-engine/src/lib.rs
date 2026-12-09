//! Headless YouTube Music search, InnerTube resolution, parallel streaming,
//! and audio decoding engine derived from `grapedjuice/ytm-rs` (GPL-3.0-only).

pub mod hls;
pub mod innertube;
pub mod link;
pub mod locale;
pub mod model;
pub mod opus;
pub mod sponsorblock;
pub mod stream;
pub mod ytm;
pub mod ytmapi;

pub use stream::TrackDecoder;
pub use ytmapi::Api;

/// Placeholder version helper for workspace bootstrap verification.
pub fn engine_name() -> &'static str {
    "ytm-engine"
}
