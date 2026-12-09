//! Queue inspection and manipulation commands: `/queue`, `/nowplaying`,
//! `/loop`, `/shuffle`, `/remove`, and `/clear`.

use serenity::all::{CreateEmbed, CreateEmbedFooter};
use ytm_engine::model;

use crate::commands::{
    Context, DEFAULT_PROGRESS_BAR_WIDTH, EMBED_ACCENT, Error, format_duration, render_progress_bar,
    require_guild_id, require_same_vc_if_connected, track_artist_or_unknown, track_duration_label,
    track_watch_url,
};
use crate::state::LoopMode;

const QUEUE_PAGE_SIZE: usize = 10;

/// Choices for the `/loop` slash command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, poise::ChoiceParameter)]
pub enum LoopChoice {
    #[name = "off"]
    Off,
    #[name = "track"]
    Track,
    #[name = "queue"]
    Queue,
}

impl From<LoopChoice> for LoopMode {
    fn from(choice: LoopChoice) -> Self {
        match choice {
            LoopChoice::Off => LoopMode::Off,
            LoopChoice::Track => LoopMode::Track,
            LoopChoice::Queue => LoopMode::Queue,
        }
    }
}

fn loop_mode_label(mode: LoopMode) -> &'static str {
    match mode {
        LoopMode::Off => "Off",
        LoopMode::Track => "Track",
        LoopMode::Queue => "Queue",
    }
}

/// Show the current queue and active track.
#[poise::command(slash_command, guild_only)]
pub async fn queue(
    ctx: Context<'_>,
    #[description = "Page number (10 tracks per page)"]
    #[min = 1]
    page: Option<usize>,
) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    let requested_page = page.unwrap_or(1);

    let (current_summary, upcoming_total, page_items, loop_mode, autoplay_radio, volume_pct) = {
        let gs = ctx.data().guild_state(guild_id);
        let state = gs.lock().await;

        let current_summary = state.current.as_ref().map(|active| {
            format!(
                "**[{}]({})** — {} (`{}`) • <@{}>",
                active.queued.track.title,
                track_watch_url(&active.queued.track.id),
                track_artist_or_unknown(&active.queued.track),
                track_duration_label(&active.queued.track),
                active.queued.requester,
            )
        });

        let total = state.queue.len();
        let total_pages = total.div_ceil(QUEUE_PAGE_SIZE).max(1);
        if requested_page > total_pages {
            anyhow::bail!("Page {requested_page} is out of range (total pages: {total_pages}).");
        }

        let start = (requested_page - 1) * QUEUE_PAGE_SIZE;
        let items: Vec<String> = state
            .queue
            .iter()
            .skip(start)
            .take(QUEUE_PAGE_SIZE)
            .enumerate()
            .map(|(offset, q)| {
                let pos = start + offset + 1;
                format!(
                    "**{pos}.** [{}]({}) — {} (`{}`) • <@{}>",
                    q.track.title,
                    track_watch_url(&q.track.id),
                    track_artist_or_unknown(&q.track),
                    track_duration_label(&q.track),
                    q.requester,
                )
            })
            .collect();

        (
            current_summary,
            total,
            items,
            state.loop_mode,
            state.autoplay_radio,
            (state.volume * 100.0).round() as u16,
        )
    };

    let total_pages = upcoming_total.div_ceil(QUEUE_PAGE_SIZE).max(1);
    let now_playing_text = current_summary.as_deref().unwrap_or("Nothing playing.");
    let upcoming_text = if page_items.is_empty() {
        "The upcoming queue is empty.".to_owned()
    } else {
        page_items.join("\n")
    };

    let radio_label = if autoplay_radio { "On" } else { "Off" };
    let embed = CreateEmbed::new()
        .title("Playback Queue")
        .color(EMBED_ACCENT)
        .field("Now Playing", now_playing_text, false)
        .field("Up Next", upcoming_text, false)
        .footer(CreateEmbedFooter::new(format!(
            "Page {requested_page}/{total_pages} • {upcoming_total} queued • Loop: {} • Radio: {radio_label} • Volume: {volume_pct}%",
            loop_mode_label(loop_mode)
        )));

    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

/// Show details and a live progress bar for the currently playing track.
#[poise::command(slash_command, guild_only)]
pub async fn nowplaying(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;

    let (active, loop_mode, autoplay_radio) = {
        let gs = ctx.data().guild_state(guild_id);
        let state = gs.lock().await;
        let active = state
            .current
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Nothing is currently playing."))?;
        (active, state.loop_mode, state.autoplay_radio)
    };

    let start_offset = active.queued.start_at.unwrap_or_default();
    let elapsed = match active.handle.get_info().await {
        Ok(info) => info.position + start_offset,
        Err(_) => active.started_at.elapsed() + start_offset,
    };

    let track = &active.queued.track;
    let total_secs = track.duration.map(u64::from);
    let progress = render_progress_bar(elapsed.as_secs(), total_secs, DEFAULT_PROGRESS_BAR_WIDTH);

    let mut embed = CreateEmbed::new()
        .title(&track.title)
        .url(track_watch_url(&track.id))
        .author(serenity::builder::CreateEmbedAuthor::new("Now Playing"))
        .color(EMBED_ACCENT)
        .description(progress)
        .field("Artist", track_artist_or_unknown(track), true)
        .field(
            "Requested by",
            format!("<@{}>", active.queued.requester),
            true,
        );

    if let Some(album) = &track.album {
        embed = embed.field("Album", &album.name, true);
    }

    if let Some(thumb) = model::pick(&track.thumbs, 544) {
        embed = embed.thumbnail(thumb);
    }

    let radio_label = if autoplay_radio { "On" } else { "Off" };
    embed = embed.footer(CreateEmbedFooter::new(format!(
        "Loop: {} • Radio: {radio_label} • Elapsed: {}",
        loop_mode_label(loop_mode),
        format_duration(elapsed.as_secs())
    )));

    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

/// Set the repeat mode for this server (`off`, `track`, or `queue`).
#[poise::command(slash_command, rename = "loop", guild_only)]
pub async fn loop_cmd(
    ctx: Context<'_>,
    #[description = "Repeat mode"] mode: LoopChoice,
) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let loop_mode: LoopMode = mode.into();
    {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        state.loop_mode = loop_mode;
    }

    ctx.say(format!(
        "Loop mode set to **{}**.",
        loop_mode_label(loop_mode)
    ))
    .await?;
    Ok(())
}

/// Shuffle all upcoming tracks in the queue.
#[poise::command(slash_command, guild_only)]
pub async fn shuffle(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let count = {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        if state.queue.len() < 2 {
            anyhow::bail!("Need at least 2 upcoming tracks in the queue to shuffle.");
        }
        state.shuffle();
        state.queue.len()
    };

    ctx.say(format!("Shuffled **{count}** upcoming tracks."))
        .await?;
    Ok(())
}

/// Remove a specific track from the upcoming queue by its 1-based position.
#[poise::command(slash_command, guild_only)]
pub async fn remove(
    ctx: Context<'_>,
    #[description = "1-based position in the upcoming queue"]
    #[min = 1]
    position: usize,
) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let removed = {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        state
            .remove(position)
            .ok_or_else(|| anyhow::anyhow!("No track at queue position #{position}."))?
    };

    ctx.say(format!(
        "Removed **{}** from position #{position}.",
        removed.track.title
    ))
    .await?;
    Ok(())
}

/// Clear all upcoming tracks from the queue (keeps the current track playing).
#[poise::command(slash_command, guild_only)]
pub async fn clear(ctx: Context<'_>) -> Result<(), Error> {
    let guild_id = require_guild_id(ctx)?;
    require_same_vc_if_connected(ctx, guild_id).await?;

    let removed = {
        let gs = ctx.data().guild_state(guild_id);
        let mut state = gs.lock().await;
        state.clear_upcoming()
    };

    if removed == 0 {
        ctx.say("The upcoming queue is already empty.").await?;
    } else {
        ctx.say(format!(
            "Cleared **{removed}** upcoming track(s) from the queue."
        ))
        .await?;
    }
    Ok(())
}
