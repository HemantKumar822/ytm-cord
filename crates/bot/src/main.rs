//! `ytm-cord` — Headless Discord music bot entrypoint.

// Wired by Task 6 (player & commands).
#[allow(dead_code)]
pub mod audio_bridge;
#[allow(dead_code)]
pub mod config;
#[allow(dead_code)]
pub mod state;

use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,ytm_cord=debug")),
        )
        .init();

    // Touch core crate types in skeleton so workspace dependency linking is verified.
    let _ = std::any::type_name::<songbird::Songbird>();
    let _ = std::any::type_name::<serenity::Client>();
    let _ = std::any::type_name::<poise::Framework<(), anyhow::Error>>();

    tracing::info!("{} skeleton initialized", ytm_engine::engine_name());
}
