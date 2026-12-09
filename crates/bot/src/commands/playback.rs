//! Playback-control slash commands: `/play`, `/search`, `/skip`, `/pause`,
//! `/resume`, `/stop`, `/leave`, `/volume`, and `/radio`.

use std::time::Duration;

use serenity::all::{
    ButtonStyle, ComponentInteractionDataKind, CreateActionRow, CreateButton, CreateEmbed,
    CreateEmbedFooter, CreateInteractionResponse, CreateSelectMenu, CreateSelectMenuKind,
    CreateSelectMenuOption, UserId,
};
use ytm_engine::link::Link;
use ytm_engine::model::{self, Target};
use ytm_engine::ytm;

use crate::commands::{
    Context, EMBED_ACCENT, Error, QueryInput, build_track_embed, classify_query, require_guild_id,
    require_same_vc_if_connected, require_songbird, track_artist_or_unknown, track_duration_label,
    track_watch_url,
};
use crate::player;
use crate::state::QueuedTrack;

const PLAYLIST_FETCH_LIMIT: usize = 200;
const SEARCH_LIMIT: usize = 5;
const SEARCH_TIMEOUT_SECS: u64 = 60;

enum ResolvedInput {
    Single(QueuedTrack),
    Collection {
        title: String,
        tracks: Vec<QueuedTrack>,
    },
}

/// Play a YouTube Music song, album, playlist, artist top tracks, or search query.
#[poise::command(slash_command, guild_only)]
pub async fn play(
    ctx: Context<'_>,
    #[description = "Song name, artist, or YouTube / YouTube Music URL"] query: String,
) -> Result<(), Error> {
    ctx.defer().await?;

    let guild_id = require_guild_id(ctx)?;
    let requester = ctx.author().id;
    let parsed = classify_query(&query)?;

    // Join caller VC early so missing VC or voice permissions fail fast.
    player::join_caller_vc(ctx, guild_id, requester).await?;
    let songbird = require_songbird(ctx).await?;

    let api = &ctx.data().api;
    let resolved = match parsed {
        QueryInput::Link(link) => resolve_link(api, link, requester).await?,
        QueryInput::Search(term) => {
            let mut tracks = ytm::search_songs(api, term, false).await?;
            if tracks.is_empty() {
                tracks = ytm::search_videos(api, term, false).await?;
            }
            let first = tracks
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("No results found for `{term}`."))?;
            ResolvedInput::Single(QueuedTrack {
                track: first,
                requester,
                start_at: None,
            })
        }
    };

    let data = ctx.data().clone();
    let http = ctx.serenity_context().http.clone();
    let text_channel = ctx.channel_id();

    match resolved {
        ResolvedInput::Single(queued) => {
            let track = queued.track.clone();
            let started_now = player::enqueue_tracks(
                guild_id,
                songbird,
                data.clone(),
                http,
                text_channel,
                vec![queued],
            )
            .await?;

            let embed = if started_now {
                build_track_embed("Now Playing", &track, requester, None)
            } else {
                let pos = {
                    let gs = data.guild_state(guild_id);
                    let state = gs.lock().await;
                    state.queue.len()
                };
                build_track_embed(
                    "Added to Queue",
                    &track,
                    requester,
                    Some(format!("Queue position: #{pos}")),
                )
            };
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
        }
        ResolvedInput::Collection { title, tracks } => {
            let count = tracks.len();
            let first_track = tracks[0].track.clone();
            let started_now =
                player::enqueue_tracks(guild_id, songbird, data, http, text_channel, tracks)
                    .await?;

            let description = if started_now {
                format!(
                    "Now playing **[{}]({})** and queued **{}** more track(s) from **{title}**.",
                    first_track.title,
                    track_watch_url(&first_track.id),
                    count.saturating_sub(1)
                )
            } else {
                format!("Queued **{count}** track(s) from **{title}**.")
            };

            let mut embed = CreateEmbed::new()
                .title(title)
                .description(description)
                .color(EMBED_ACCENT)
                .field("Tracks added", count.to_string(), true)
                .field("Requested by", format!("<@{requester}>"), true);

            if let Some(thumb) = model::pick(&first_track.thumbs, 544) {
                embed = embed.thumbnail(thumb);
            }

            ctx.send(poise::CreateReply::default().embed(embed)).await?;
        }
    }

    Ok(())
}

/// Search YouTube Music and pick from the top 5 songs interactively.
#[poise::command(slash_command, guild_only)]
pub async fn search(
    ctx: Context<'_>,
    #[description = "Song or artist to search for"] query: String,
) -> Result<(), Error> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Please enter a search query.");
    }

    ctx.defer().await?;

    let guild_id = require_guild_id(ctx)?;
    let requester = ctx.author().id;
    let api = &ctx.data().api;

    let mut results = ytm::search_songs(api, trimmed, false).await?;
    if results.is_empty() {
        results = ytm::search_videos(api, trimmed, false).await?;
    }
    results.truncate(SEARCH_LIMIT);

    if results.is_empty() {
        anyhow::bail!("No results found for `{trimmed}`.");
    }

    let mut lines = Vec::with_capacity(results.len());
    let mut options = Vec::with_capacity(results.len());
    for (idx, track) in results.iter().enumerate() {
        let num = idx + 1;
        let artist = track_artist_or_unknown(track);
        let dur = track_duration_label(track);
        lines.push(format!(
            "**{num}.** [{}]({}) — {} (`{dur}`)",
            track.title,
            track_watch_url(&track.id),
            artist
        ));

        let label = truncate_for_discord(&format!("{num}. {}", track.title), 100);
        let desc = truncate_for_discord(&format!("{artist} • {dur}"), 100);
        options.push(CreateSelectMenuOption::new(label, idx.to_string()).description(desc));
    }

    let select = CreateSelectMenu::new("ytm_search_pick", CreateSelectMenuKind::String { options })
        .placeholder("Choose a track to play...");

    let cancel_btn = CreateButton::new("ytm_search_cancel")
        .label("Cancel")
        .style(ButtonStyle::Secondary);

    let embed = CreateEmbed::new()
        .title(format!("Search results for \"{trimmed}\""))
        .description(lines.join("\n"))
        .color(EMBED_ACCENT)
        .footer(CreateEmbedFooter::new(
            "Select a track within 60 seconds to play or enqueue it.",
        ));

    let reply = ctx
        .send(poise::CreateReply::default().embed(embed).components(vec![
            CreateActionRow::SelectMenu(select),
            CreateActionRow::Buttons(vec![cancel_btn]),
        ]))
        .await?;

    let msg = reply.message().await?;
    let interaction = msg
        .await_component_interaction(ctx.serenity_context())
        .author_id(requester)
        .timeout(Duration::from_secs(SEARCH_TIMEOUT_SECS))
        .await;

    let Some(interaction) = interaction else {
        let expired = CreateEmbed::new()
            .title("Search timed out")
            .description("No track was selected within 60 seconds.")
            .color(EMBED_ACCENT);
        reply
            .edit(
                ctx,
                poise::CreateReply::default()
                    .embed(expired)
                    .components(vec![]),
            )
            .await?;
        return Ok(());
    };

    if interaction.data.custom_id == "ytm_search_cancel" {
        let cancelled = CreateEmbed::new()
            .title("Search cancelled")
            .color(EMBED_ACCENT);
        interaction
            .create_response(
                ctx.http(),
                CreateInteractionResponse::UpdateMessage(
                    serenity::builder::CreateInteractionResponseMessage::new()
                        .embed(cancelled)
                        .components(vec![]),
                ),
            )
            .await?;
        return Ok(());
    }

    let picked_idx = match &interaction.data.kind {
        ComponentInteractionDataKind::StringSelect { values } => values
            .first()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&i| i < results.len()),
        _ => None,
    };

    let Some(idx) = picked_idx else {
        return Ok(());
    };

    interaction.defer(ctx.http()).await?;

    let chosen = results.swap_remove(idx);
    if let Err(err) = player::join_caller_vc(ctx, guild_id, requester).await {
        let err_embed = CreateEmbed::new()
            .title("Could not start playback")
            .description(err.to_string())
            .color(EMBED_ACCENT);
        reply
            .edit(
                ctx,
                poise::CreateReply::default()
                    .embed(err_embed)
                    .components(vec![]),
            )
            .await?;
        return Ok(());
    }

    let songbird = require_songbird(ctx).await?;
    let data = ctx.data().clone();
    let http = ctx.serenity_context().http.clone();
    let queued = QueuedTrack {
        track: chosen.clone(),
        requester,
        start_at: None,
    };
    let started_now = player::enqueue_tracks(
        guild_id,
        songbird,
        data.clone(),
        http,
        ctx.channel_id(),
        vec![queued],
    )
    .await?;

    let result_embed = if started_now {
        build_track_embed("Now Playing", &chosen, requester, None)
    } else {
        let pos = {
            let gs = data.guild_state(guild_id);
            let state = gs.lock().await;
            state.queue.len()
        };
        build_track_embed(
            "Added to Queue",
            &chosen,
            requester,
            Some(format!("Queue position: #{pos}")),
        )
    };

    reply
        .edit(
            ctx,
            poise::CreateReply::default()
                .embed(result_embed)
                .components(vec![]),
        )
        .await?;

    Ok(())
}

/// Skip the current track (or multiple upcoming tracks).
#[poise::command(slash_command, guild_only)]
pub async fn skip(
    ctx: Context<'_>,
    #[description = "Number of tracks to skip (default 1)"]
    #[min = 1]
    count: Option<usize>,
) -> Result<(), Error> {
    let count = count.unwrap_or(1);
    if count == 0 {
        anyhow::bail!("Skip count must be at least 1.");
    }

    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let handle = {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        state
            .skip(count)
            .ok_or_else(|| anyhow::anyhow!("Nothing is currently playing."))?
    };

    let _ = handle.stop();

    if count == 1 {
        ctx.say("Skipped the current track.").await?;
    } else {
        ctx.say(format!("Skipped **{count}** tracks.")).await?;
    }
    Ok(())
}

/// Pause the currently playing track.
#[poise::command(slash_command, guild_only)]
pub async fn pause(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let handle = {
        let gs = ctx.data().guild_state(guild_id);
        let state = gs.lock().await;
        state
            .current
            .as_ref()
            .map(|a| a.handle.clone())
            .ok_or_else(|| anyhow::anyhow!("Nothing is currently playing."))?
    };

    handle
        .pause()
        .map_err(|err| anyhow::anyhow!("Failed to pause playback: {err}"))?;
    ctx.say("Paused playback.").await?;
    Ok(())
}

/// Resume the paused track.
#[poise::command(slash_command, guild_only)]
pub async fn resume(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let handle = {
        let gs = ctx.data().guild_state(guild_id);
        let state = gs.lock().await;
        state
            .current
            .as_ref()
            .map(|a| a.handle.clone())
            .ok_or_else(|| anyhow::anyhow!("Nothing is currently playing."))?
    };

    handle
        .play()
        .map_err(|err| anyhow::anyhow!("Failed to resume playback: {err}"))?;
    ctx.say("Resumed playback.").await?;
    Ok(())
}

/// Stop playback, clear the queue, and disconnect from the voice channel.
#[poise::command(slash_command, guild_only)]
pub async fn stop(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;
    let songbird = require_songbird(ctx).await?;

    let handle = {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        state.stop()
    };

    if let Some(h) = handle {
        let _ = h.stop();
    }

    if songbird.get(guild_id).is_some()
        && let Err(err) = songbird.remove(guild_id).await
    {
        tracing::warn!(%guild_id, "failed to leave voice channel on /stop: {err:?}");
    }

    ctx.say("Stopped playback, cleared the queue, and left the voice channel.")
        .await?;
    Ok(())
}

/// Disconnect the bot from the voice channel.
#[poise::command(slash_command, guild_only)]
pub async fn leave(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;
    let songbird = require_songbird(ctx).await?;

    if songbird.get(guild_id).is_none() {
        anyhow::bail!("I'm not connected to a voice channel.");
    }

    let handle = {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        state.stop()
    };

    if let Some(h) = handle {
        let _ = h.stop();
    }

    songbird
        .remove(guild_id)
        .await
        .map_err(|err| anyhow::anyhow!("Failed to leave voice channel: {err}"))?;

    ctx.say("Left the voice channel.").await?;
    Ok(())
}

/// Set playback volume for this server (0–150%).
#[poise::command(slash_command, guild_only)]
pub async fn volume(
    ctx: Context<'_>,
    #[description = "Volume percentage (0-150)"]
    #[min = 0]
    #[max = 150]
    percent: u16,
) -> Result<(), Error> {
    anyhow::ensure!(percent <= 150, "Volume must be between 0% and 150%.");

    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let vol = f32::from(percent) / 100.0;
    let handle = {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        state.volume = vol;
        state.current.as_ref().map(|a| a.handle.clone())
    };

    if let Some(h) = handle
        && let Err(err) = h.set_volume(vol)
    {
        tracing::warn!(%guild_id, "failed to update active track volume: {err:?}");
    }

    ctx.say(format!("Volume set to **{percent}%**.")).await?;
    Ok(())
}

/// Toggle or set YouTube Music autoplay radio when the queue finishes.
#[poise::command(slash_command, guild_only)]
pub async fn radio(
    ctx: Context<'_>,
    #[description = "Enable or disable autoplay radio (omit to toggle)"] enabled: Option<bool>,
) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let new_state = {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        let next = enabled.unwrap_or(!state.autoplay_radio);
        state.autoplay_radio = next;
        next
    };

    let status = if new_state { "enabled" } else { "disabled" };
    ctx.say(format!("Autoplay radio is now **{status}**."))
        .await?;
    Ok(())
}

async fn resolve_link(
    api: &ytm_engine::Api,
    link: Link,
    requester: UserId,
) -> anyhow::Result<ResolvedInput> {
    match link {
        Link::Song { id, start, .. } => {
            let track = ytm::song(api, &id, false)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Could not find a playable track for `{id}`."))?;
            Ok(ResolvedInput::Single(QueuedTrack {
                track,
                requester,
                start_at: start.map(|s| Duration::from_secs(u64::from(s))),
            }))
        }
        Link::Page(target) => resolve_target(api, target, requester).await,
        Link::Resolve(url) => {
            let target = ytm::resolve(api, &url)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Could not resolve `{url}` on YouTube Music."))?;
            resolve_target(api, target, requester).await
        }
    }
}

async fn resolve_target(
    api: &ytm_engine::Api,
    target: Target,
    requester: UserId,
) -> anyhow::Result<ResolvedInput> {
    match target {
        Target::Song(track) => Ok(ResolvedInput::Single(QueuedTrack {
            track,
            requester,
            start_at: None,
        })),
        Target::Album(id) => {
            let album = ytm::album(api, &id).await?;
            if album.tracks.is_empty() {
                anyhow::bail!("Album `{}` has no playable tracks.", album.title);
            }
            Ok(ResolvedInput::Collection {
                title: album.title,
                tracks: wrap_tracks(album.tracks, requester),
            })
        }
        Target::Playlist(id) => {
            let playlist = ytm::playlist(api, &id, false, Some(PLAYLIST_FETCH_LIMIT)).await?;
            if playlist.tracks.is_empty() {
                anyhow::bail!("Playlist `{}` has no playable tracks.", playlist.title);
            }
            Ok(ResolvedInput::Collection {
                title: playlist.title,
                tracks: wrap_tracks(playlist.tracks, requester),
            })
        }
        Target::Artist(id) => {
            let artist = ytm::artist(api, &id, false).await?;
            let tracks = if !artist.top.is_empty() {
                artist.top
            } else if let Some(pid) = artist.top_playlist {
                ytm::playlist(api, &pid, false, Some(50)).await?.tracks
            } else {
                Vec::new()
            };
            if tracks.is_empty() {
                anyhow::bail!("Artist `{}` has no top tracks available.", artist.name);
            }
            Ok(ResolvedInput::Collection {
                title: format!("{} — Top Songs", artist.name),
                tracks: wrap_tracks(tracks, requester),
            })
        }
    }
}

fn wrap_tracks(tracks: Vec<ytm_engine::model::Track>, requester: UserId) -> Vec<QueuedTrack> {
    tracks
        .into_iter()
        .map(|track| QueuedTrack {
            track,
            requester,
            start_at: None,
        })
        .collect()
}

fn truncate_for_discord(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let mut shortened: String = head.chars().take(max_chars.saturating_sub(1)).collect();
        shortened.push('…');
        shortened
    } else {
        head
    }
}
