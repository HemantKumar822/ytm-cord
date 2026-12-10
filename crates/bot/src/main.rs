#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! `ytm-cord` — Discord music bot powered by `ytm-engine` and `songbird`.

pub mod audio_bridge;
pub mod autostart;
pub mod commands;
pub mod config;
#[cfg(windows)]
pub mod desktop_app;
pub mod log_feed;
pub mod player;
pub mod setup;
pub mod state;

use std::sync::Arc;

use serenity::all::{ClientBuilder, FullEvent, GatewayIntents};
use songbird::{SerenityInit, Songbird};
use tokio::sync::oneshot;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::prelude::*;

use crate::config::BotConfig;
use crate::state::BotData;

/// Live runtime status reported to the desktop tray / setup UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeStatus {
    NeedsSetup,
    Connecting,
    Online {
        bot_name: String,
        app_id: String,
        guild_count: usize,
        guilds: Vec<String>,
    },
    Error(String),
}

fn main() {
    let action = match parse_cli_args(std::env::args()) {
        Ok(action) => action,
        Err(err) => {
            eprintln!("Error: {err}");
            eprintln!();
            print_usage();
            std::process::exit(2);
        }
    };

    match action {
        CliAction::Help => {
            print_usage();
        }
        CliAction::Version => {
            println!("ytm-cord {}", env!("CARGO_PKG_VERSION"));
        }
        CliAction::AutostartOn => {
            if let Err(err) = autostart::enable() {
                eprintln!("Error: {err:#}");
                std::process::exit(1);
            }
            println!(
                "Enabled Windows login auto-start (HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run -> ytm-cord)."
            );
        }
        CliAction::AutostartOff => {
            if let Err(err) = autostart::disable() {
                eprintln!("Error: {err:#}");
                std::process::exit(1);
            }
            println!("Disabled Windows login auto-start for ytm-cord.");
        }
        CliAction::Run {
            force_setup,
            background,
            cli_mode,
        } => {
            config::load_dotenv();

            #[cfg(windows)]
            if !cli_mode {
                init_logging(true);
                if let Err(err) = desktop_app::run_desktop_tray(force_setup, background) {
                    tracing::error!("desktop tray app failed: {err:#}");
                    std::process::exit(1);
                }
                return;
            }

            let _ = cli_mode;
            init_logging(background);
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    tracing::error!("failed to build tokio runtime: {err:#}");
                    std::process::exit(1);
                }
            };

            rt.block_on(async move {
                if force_setup || config::needs_setup() {
                    if let Err(err) = setup::run_setup_wizard().await {
                        tracing::error!("setup wizard failed: {err:#}");
                        std::process::exit(1);
                    }
                    config::load_dotenv_override();
                }

                if let Err(err) = run_cli().await {
                    tracing::error!("fatal startup error: {err:#}");
                    std::process::exit(1);
                }
            });
        }
    }
}

fn init_logging(to_file: bool) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,ytm_cord=debug"));

    if to_file {
        let log_path = config::resolve_log_path();
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            tracing_subscriber::registry()
                .with(filter)
                .with(log_feed::layer())
                .with(
                    tracing_subscriber::fmt::layer()
                        .with_ansi(false)
                        .with_writer(std::sync::Mutex::new(file)),
                )
                .init();
            tracing::info!(log = %log_path.display(), "initialized ytm-cord file logging");
            return;
        }
    }

    tracing_subscriber::registry()
        .with(filter)
        .with(log_feed::layer())
        .with(tracing_subscriber::fmt::layer())
        .init();
}

fn print_usage() {
    println!(
        "ytm-cord {} — Lightweight Discord music bot powered by ytm-engine and Songbird\n\n\
         USAGE:\n\
         \x20 ytm-cord [FLAGS]\n\n\
         FLAGS:\n\
         \x20 --setup           Open the Setup & Settings window (or browser wizard in CLI mode)\n\
         \x20 --autostart-on    Enable silent background auto-start on Windows login\n\
         \x20 --autostart-off   Disable Windows login auto-start\n\
         \x20 --background      Start silently in the system tray and log to ytm-cord.log\n\
         \x20 --cli             Run in terminal/CLI mode without desktop tray UI\n\
         \x20 -h, --help        Print help information\n\
         \x20 -V, --version     Print version information",
        env!("CARGO_PKG_VERSION")
    );
}

async fn run_cli() -> anyhow::Result<()> {
    let config = BotConfig::from_env()?;
    let (shutdown_tx, shutdown_rx) = oneshot::channel();

    tokio::spawn(async move {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::warn!("failed to listen for Ctrl+C: {err}");
        } else {
            tracing::info!("Ctrl+C received; shutting down gracefully");
        }
        let _ = shutdown_tx.send(());
    });

    run_with_control(config, shutdown_rx, |_| {}).await
}

/// Start the Discord gateway client and run until `shutdown_rx` fires or the client exits.
pub async fn run_with_control(
    config: BotConfig,
    mut shutdown_rx: oneshot::Receiver<()>,
    on_status: impl Fn(RuntimeStatus) + Send + Sync + 'static,
) -> anyhow::Result<()> {
    let token = config.discord_token.clone();
    let dev_guild_id = config.guild_id;

    let data = Arc::new(BotData::new(config));
    let shutdown_data = data.clone();

    let songbird = Songbird::serenity();
    let shutdown_songbird = songbird.clone();
    let status_cb: crate::state::StatusCallback = Arc::new(on_status);
    *data.status_cb.lock().unwrap_or_else(|e| e.into_inner()) = Some(status_cb);

    let framework = poise::Framework::builder()
        .options(poise::FrameworkOptions {
            commands: commands::all_commands(),
            pre_command: |ctx| {
                Box::pin(async move {
                    tracing::info!(
                        command = %format!("/{}", ctx.command().qualified_name),
                        user = %ctx.author().name,
                        "running slash command"
                    );
                })
            },
            event_handler: |ctx, event, framework, data| {
                Box::pin(handle_serenity_event(ctx, event, framework, data))
            },
            on_error: |error| Box::pin(on_error(error)),
            ..Default::default()
        })
        .setup(move |ctx, ready, framework| {
            let data = data.clone();
            Box::pin(async move {
                tracing::info!(
                    user = %ready.user.name,
                    servers = ready.guilds.len(),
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
                if ready.guilds.is_empty() {
                    tracing::warn!(
                        "bot connected to Discord, but has not joined any server yet — use Invite Bot to Server ('Add to Server')"
                    );
                }
                {
                    let mut id = data.app_identity.lock().unwrap_or_else(|e| e.into_inner());
                    id.0 = ready.user.name.clone();
                    id.1 = ready.application.id.to_string();
                }
                data.emit_online_status(ready.guilds.len());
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
        _ = &mut shutdown_rx => {
            tracing::info!("shutdown signal received; closing active voice calls");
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

async fn handle_serenity_event(
    _ctx: &serenity::all::Context,
    event: &FullEvent,
    _framework: poise::FrameworkContext<'_, Arc<BotData>, commands::Error>,
    data: &Arc<BotData>,
) -> Result<(), commands::Error> {
    match event {
        FullEvent::GuildCreate { guild, is_new } => {
            let prev = data.guild_names.insert(guild.id, guild.name.clone());
            if prev.is_none() || *is_new == Some(true) {
                tracing::info!(
                    server = %guild.name,
                    total_servers = data.guild_names.len(),
                    "bot is active in Discord server"
                );
            }
            data.emit_online_status(0);
        }
        FullEvent::GuildDelete { incomplete, .. } => {
            data.guild_names.remove(&incomplete.id);
            tracing::warn!(guild_id = %incomplete.id, "removed from Discord server");
            data.emit_online_status(0);
        }
        _ => {}
    }
    Ok(())
}

async fn on_error(error: poise::FrameworkError<'_, Arc<BotData>, commands::Error>) {
    match error {
        poise::FrameworkError::GuildOnly { ctx, .. } => {
            let bot_name = ctx.cache().current_user().name.clone();
            let msg = if ctx.guild_id().is_some() {
                format!(
                    "**{bot_name} is not a member of this server yet.**\n\n\
                     Discord ran `/{}` via a personal **Add to My Apps** (User Install) link, so {bot_name} cannot see members or join voice channels here.\n\
                     Open **ytm-cord** -> **Invite Bot to Server**, pick **Add to Server**, and select this server.",
                    ctx.command().qualified_name
                )
            } else {
                "Music commands only work inside a Discord server channel, not in DMs.".to_owned()
            };
            tracing::warn!(
                command = %format!("/{}", ctx.command().qualified_name),
                user = %ctx.author().name,
                guild_id = ?ctx.guild_id(),
                "command blocked: bot is not installed as a server member here"
            );
            if let Err(send_err) = ctx
                .send(poise::CreateReply::default().content(msg).ephemeral(true))
                .await
            {
                tracing::debug!("failed to send GuildOnly explanation: {send_err:?}");
            }
        }
        poise::FrameworkError::Command { error, ctx, .. } => {
            let cmd_name = ctx.command().qualified_name.clone();
            tracing::warn!(command = %cmd_name, user = %ctx.author().name, "command error: {error:#}");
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum CliAction {
    Run {
        force_setup: bool,
        background: bool,
        cli_mode: bool,
    },
    AutostartOn,
    AutostartOff,
    Help,
    Version,
}

fn parse_cli_args<I, S>(args: I) -> anyhow::Result<CliAction>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut force_setup = false;
    let mut background = false;
    let mut cli_mode = false;
    let mut autostart_on = false;
    let mut autostart_off = false;

    for raw in args.into_iter().skip(1) {
        match raw.as_ref() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--setup" => force_setup = true,
            "--background" => background = true,
            "--cli" => cli_mode = true,
            "--autostart-on" => autostart_on = true,
            "--autostart-off" => autostart_off = true,
            other => anyhow::bail!("unknown option '{other}'; run with --help for usage"),
        }
    }

    if autostart_on && autostart_off {
        anyhow::bail!("--autostart-on and --autostart-off cannot be used together");
    }
    if autostart_on {
        return Ok(CliAction::AutostartOn);
    }
    if autostart_off {
        return Ok(CliAction::AutostartOff);
    }

    Ok(CliAction::Run {
        force_setup,
        background,
        cli_mode,
    })
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn parses_default_run_and_flags() {
        assert_eq!(
            parse_cli_args(["ytm-cord"]).unwrap(),
            CliAction::Run {
                force_setup: false,
                background: false,
                cli_mode: false,
            }
        );
        assert_eq!(
            parse_cli_args(["ytm-cord", "--setup"]).unwrap(),
            CliAction::Run {
                force_setup: true,
                background: false,
                cli_mode: false,
            }
        );
        assert_eq!(
            parse_cli_args(["ytm-cord", "--background"]).unwrap(),
            CliAction::Run {
                force_setup: false,
                background: true,
                cli_mode: false,
            }
        );
        assert_eq!(
            parse_cli_args(["ytm-cord", "--cli"]).unwrap(),
            CliAction::Run {
                force_setup: false,
                background: false,
                cli_mode: true,
            }
        );
        assert_eq!(
            parse_cli_args(["ytm-cord", "--autostart-on"]).unwrap(),
            CliAction::AutostartOn
        );
        assert_eq!(
            parse_cli_args(["ytm-cord", "--autostart-off"]).unwrap(),
            CliAction::AutostartOff
        );
        assert_eq!(
            parse_cli_args(["ytm-cord", "--help"]).unwrap(),
            CliAction::Help
        );
        assert_eq!(parse_cli_args(["ytm-cord", "-h"]).unwrap(), CliAction::Help);
        assert_eq!(
            parse_cli_args(["ytm-cord", "--version"]).unwrap(),
            CliAction::Version
        );
        assert_eq!(
            parse_cli_args(["ytm-cord", "-V"]).unwrap(),
            CliAction::Version
        );
    }

    #[test]
    fn rejects_unknown_cli_flags() {
        let err = parse_cli_args(["ytm-cord", "--bogus"]).unwrap_err();
        assert!(err.to_string().contains("--bogus"));
    }
}
