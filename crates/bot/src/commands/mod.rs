//! Slash command registration, shared context helpers, formatting, and query parsing.

pub mod playback;
pub mod queue;

use std::sync::Arc;

use serenity::all::{ChannelId, Colour, CreateEmbed, CreateEmbedFooter, GuildId};
use songbird::Songbird;
use ytm_engine::link::{self, Link};
use ytm_engine::model::{self, Track};

use crate::state::BotData;

pub type Error = anyhow::Error;
pub type Context<'a> = poise::Context<'a, Arc<BotData>, Error>;

pub const EMBED_ACCENT: Colour = Colour::new(0xFF0033);
pub const DEFAULT_PROGRESS_BAR_WIDTH: usize = 16;

/// All 15 slash commands registered by `ytm-cord`.
pub fn all_commands() -> Vec<poise::Command<Arc<BotData>, Error>> {
    vec![
        playback::play(),
        playback::search(),
        playback::skip(),
        playback::pause(),
        playback::resume(),
        playback::stop(),
        playback::leave(),
        playback::volume(),
        playback::radio(),
        queue::queue(),
        queue::nowplaying(),
        queue::loop_cmd(),
        queue::shuffle(),
        queue::remove(),
        queue::clear(),
    ]
}

/// Extract the guild ID from a guild-only command invocation.
pub fn require_guild_id(ctx: Context<'_>) -> anyhow::Result<GuildId> {
    ctx.guild_id()
        .ok_or_else(|| anyhow::anyhow!("This command can only be used inside a server."))
}

/// Retrieve the registered [`Songbird`] voice manager.
pub async fn require_songbird(ctx: Context<'_>) -> anyhow::Result<Arc<Songbird>> {
    songbird::get(ctx.serenity_context())
        .await
        .ok_or_else(|| anyhow::anyhow!("Voice client is not initialized."))
}

/// Verify the caller is in a voice channel, and if the bot is already connected
/// in this guild, verify they are in the same voice channel.
pub async fn require_same_vc_if_connected(
    ctx: Context<'_>,
    guild_id: GuildId,
) -> anyhow::Result<ChannelId> {
    let user_id = ctx.author().id;
    let caller_vc = {
        let guild = ctx
            .guild()
            .ok_or_else(|| anyhow::anyhow!("This command can only be used inside a server."))?;
        guild
            .voice_states
            .get(&user_id)
            .and_then(|vs| vs.channel_id)
            .ok_or_else(|| anyhow::anyhow!("You need to be in a voice channel first."))?
    };

    let songbird = require_songbird(ctx).await?;
    if let Some(call) = songbird.get(guild_id) {
        let bot_vc = { call.lock().await.current_channel() };
        if let Some(bot_channel) = bot_vc
            && bot_channel != caller_vc.into()
        {
            anyhow::bail!("You need to be in my current voice channel (<#{bot_channel}>).");
        }
    }

    Ok(caller_vc)
}

/// Format seconds as `M:SS` or `H:MM:SS`.
pub fn format_duration(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Render a deterministic text progress bar with `width` character cells.
pub fn render_progress_bar(elapsed_secs: u64, total_secs: Option<u64>, width: usize) -> String {
    let width = width.max(3);
    match total_secs {
        Some(total) if total > 0 => {
            let clamped = elapsed_secs.min(total);
            let max_idx = width - 1;
            let pos = ((clamped as f64 / total as f64) * max_idx as f64).round() as usize;
            let pos = pos.min(max_idx);

            let mut bar = String::with_capacity(width * 4);
            for i in 0..width {
                if i < pos {
                    bar.push('▬');
                } else if i == pos {
                    bar.push('🔘');
                } else {
                    bar.push('─');
                }
            }
            format!(
                "{bar} `{}` / `{}`",
                format_duration(clamped),
                format_duration(total)
            )
        }
        _ => format!(
            "{}🔘 Live / Unknown (`{}`)",
            "▬".repeat(width / 2),
            format_duration(elapsed_secs)
        ),
    }
}

/// Classification of a `/play` input string into a validated YTM/YouTube link or search text.
#[derive(Debug, PartialEq)]
pub enum QueryInput<'a> {
    Link(Link),
    Search(&'a str),
}

/// Parse a raw `/play` query into a [`Link`] or plain search string.
///
/// Rejects empty inputs and unsupported/untrusted HTTP(S) URLs instead of
/// sending raw URLs to search.
pub fn classify_query(raw: &str) -> anyhow::Result<QueryInput<'_>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Please enter a song name or a YouTube / YouTube Music URL.");
    }

    if let Some(link) = link::parse(trimmed) {
        return Ok(QueryInput::Link(link));
    }

    if looks_like_url(trimmed) {
        anyhow::bail!(
            "Unsupported or invalid URL. Please paste a valid YouTube or YouTube Music link, or enter a search query."
        );
    }

    Ok(QueryInput::Search(trimmed))
}

fn looks_like_url(text: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or("");
    let lower = first.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Build a canonical YouTube Music watch URL for a track ID.
pub fn track_watch_url(video_id: &str) -> String {
    format!("https://music.youtube.com/watch?v={video_id}")
}

/// Format track artist(s) with a clean fallback when metadata omits artists.
pub fn track_artist_or_unknown(track: &Track) -> String {
    let artist = track.artist_line();
    if artist.is_empty() {
        "Unknown artist".to_owned()
    } else {
        artist
    }
}

/// Format a track's optional duration for display (`M:SS` or `Live / Unknown`).
pub fn track_duration_label(track: &Track) -> String {
    track
        .duration
        .map(|s| format_duration(u64::from(s)))
        .unwrap_or_else(|| "Live / Unknown".to_owned())
}

/// Build a rich Discord embed for a single track (either now playing or queued).
pub fn build_track_embed(
    heading: &str,
    track: &Track,
    requester_id: serenity::all::UserId,
    footer: Option<String>,
) -> CreateEmbed {
    let mut embed = CreateEmbed::new()
        .title(&track.title)
        .url(track_watch_url(&track.id))
        .author(serenity::builder::CreateEmbedAuthor::new(heading))
        .color(EMBED_ACCENT)
        .field("Artist", track_artist_or_unknown(track), true)
        .field("Duration", track_duration_label(track), true)
        .field("Requested by", format!("<@{requester_id}>"), true);

    if let Some(album) = &track.album {
        embed = embed.field("Album", &album.name, true);
    }

    if let Some(thumb) = model::pick(&track.thumbs, 544) {
        embed = embed.thumbnail(thumb);
    }

    if let Some(text) = footer {
        embed = embed.footer(CreateEmbedFooter::new(text));
    }

    embed
}

#[cfg(test)]
mod tests {
    use super::*;
    use ytm_engine::model::Target;

    #[test]
    fn formats_durations_below_and_above_one_hour() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(5), "0:05");
        assert_eq!(format_duration(65), "1:05");
        assert_eq!(format_duration(213), "3:33");
        assert_eq!(format_duration(3600), "1:00:00");
        assert_eq!(format_duration(3725), "1:02:05");
    }

    #[test]
    fn renders_progress_bar_at_start_middle_end_and_live() {
        let start = render_progress_bar(0, Some(200), 10);
        assert!(start.starts_with("🔘─────────"));
        assert!(start.ends_with("`0:00` / `3:20`"));

        let mid = render_progress_bar(100, Some(200), 11);
        assert!(mid.starts_with("▬▬▬▬▬🔘─────"));
        assert!(mid.ends_with("`1:40` / `3:20`"));

        let clamped = render_progress_bar(500, Some(200), 10);
        assert!(clamped.starts_with("▬▬▬▬▬▬▬▬▬🔘"));
        assert!(clamped.ends_with("`3:20` / `3:20`"));

        let live = render_progress_bar(42, None, 10);
        assert!(live.contains("Live / Unknown"));
        assert!(live.contains("`0:42`"));
    }

    #[test]
    fn classifies_valid_links_search_queries_and_rejects_bad_urls() {
        assert_eq!(
            classify_query("  https://music.youtube.com/watch?v=dQw4w9WgXcQ&t=45s  ").unwrap(),
            QueryInput::Link(Link::Song {
                id: "dQw4w9WgXcQ".to_owned(),
                list: None,
                start: Some(45),
            })
        );

        assert_eq!(
            classify_query("https://youtu.be/dQw4w9WgXcQ").unwrap(),
            QueryInput::Link(Link::Song {
                id: "dQw4w9WgXcQ".to_owned(),
                list: None,
                start: None,
            })
        );

        assert_eq!(
            classify_query("https://music.youtube.com/browse/MPREb_123456").unwrap(),
            QueryInput::Link(Link::Page(Target::Album("MPREb_123456".to_owned())))
        );

        assert_eq!(
            classify_query("daft punk around the world").unwrap(),
            QueryInput::Search("daft punk around the world")
        );

        assert!(classify_query("   ").is_err());
        assert!(classify_query("https://youtube.com.evil.example/watch?v=dQw4w9WgXcQ").is_err());
        assert!(classify_query("https://example.com/not-youtube").is_err());
    }
}
