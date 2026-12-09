//! `ytm-cord` — Headless Discord music bot entrypoint.

pub mod audio_bridge;
pub mod commands;
pub mod config;
pub mod player;
pub mod state;

use std::sync::Arc;

use serenity::all::{ClientBuilder, GatewayIntents};
use songbird::{SerenityInit, Songbird};
use tracing_subscriber::EnvFilter;

use crate::config::BotConfig;
use crate::state::BotData;

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,ytm_cord=debug")),
        )
        .init();

    if let Err(err) = run().await {
        tracing::error!("fatal startup error: {err:#}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    let config = BotConfig::from_env()?;
    let token = config.discord_token.clone();
    let dev_guild_id = config.guild_id;

    let data = Arc::new(BotData::new(config));
    let shutdown_data = data.clone();

    let songbird = Songbird::serenity();
    let shutdown_songbird = songbird.clone();

    let framework = poise::Framework::builder()
        .options(poise::FrameworkOptions {
            commands: commands::all_commands(),
            on_error: |error| Box::pin(on_error(error)),
            ..Default::default()
        })
        .setup(move |ctx, ready, framework| {
            let data = data.clone();
            Box::pin(async move {
                tracing::info!(
                    user = %ready.user.name,
                    engine = ytm_engine::engine_name(),
                    "connected to Discord gateway"
                );
                if let Some(guild_id) = dev_guild_id {
                    poise::builtins::register_in_guild(
                        ctx,
                        &framework.options().commands,
                        guild_id,
                    )
                    .await?;
                    tracing::info!(%guild_id, "registered slash commands in dev guild");
                } else {
                    poise::builtins::register_globally(ctx, &framework.options().commands).await?;
                    tracing::info!("registered slash commands globally");
                }
                Ok(data)
            })
        })
        .build();

    let intents = GatewayIntents::GUILDS | GatewayIntents::GUILD_VOICE_STATES;
    let mut client = ClientBuilder::new(token, intents)
        .framework(framework)
        .register_songbird_with(songbird)
        .await?;

    let shard_manager = client.shard_manager.clone();
    let mut client_task = tokio::spawn(async move { client.start().await });

    tokio::select! {
        res = &mut client_task => {
            match res {
                Ok(Ok(())) => tracing::info!("Discord client exited cleanly"),
                Ok(Err(err)) => return Err(anyhow::anyhow!("Discord client error: {err}")),
                Err(err) => return Err(anyhow::anyhow!("Discord client task panicked: {err}")),
            }
        }
        sig = tokio::signal::ctrl_c() => {
            if let Err(err) = sig {
                tracing::warn!("failed to listen for Ctrl+C: {err}");
            } else {
                tracing::info!("Ctrl+C received; shutting down gracefully");
            }

            cleanup_active_calls(&shutdown_data, &shutdown_songbird).await;
            shard_manager.shutdown_all().await;

            if let Err(err) = client_task.await {
                tracing::warn!("client task join error during shutdown: {err}");
            }
        }
    }

    Ok(())
}

async fn cleanup_active_calls(data: &BotData, songbird: &Songbird) {
    let guild_ids: Vec<_> = data.guilds.iter().map(|entry| *entry.key()).collect();
    for guild_id in guild_ids {
        if let Some(gs) = data.guilds.get(&guild_id).map(|e| e.value().clone()) {
            let handle = {
                let mut state = gs.lock().await;
                state.stop()
            };
            if let Some(h) = handle {
                let _ = h.stop();
            }
        }
    }

    let call_guilds: Vec<_> = songbird.iter().map(|(gid, _)| gid).collect();
    for gid in call_guilds {
        if let Err(err) = songbird.remove(gid).await {
            tracing::debug!(%gid, "failed to leave voice call during shutdown: {err:?}");
        }
    }
}

async fn on_error(error: poise::FrameworkError<'_, Arc<BotData>, commands::Error>) {
    match error {
        poise::FrameworkError::Command { error, ctx, .. } => {
            let cmd_name = ctx.command().qualified_name.clone();
            tracing::warn!(command = %cmd_name, user = %ctx.author().id, "command error: {error:#}");
            if let Err(send_err) = ctx
                .send(
                    poise::CreateReply::default()
                        .content(format!("Error: {error}"))
                        .ephemeral(true),
                )
                .await
            {
                tracing::debug!("failed to send error reply: {send_err:?}");
            }
        }
        other => {
            if let Err(err) = poise::builtins::on_error(other).await {
                tracing::error!("poise error handler failed: {err:?}");
            }
        }
    }
}
