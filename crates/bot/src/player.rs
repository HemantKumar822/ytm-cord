//! Voice channel connection, track playback lifecycle, and idle disconnect management.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serenity::all::{ChannelId, GuildId, Http, UserId};
use songbird::tracks::PlayMode;
use songbird::{Call, Event, EventContext, EventHandler, Songbird, TrackEvent};
use tokio::sync::{Mutex, MutexGuard};
use ytm_engine::ytm;

use crate::audio_bridge::YtmCompose;
use crate::commands::Context;
use crate::state::{ActiveTrack, BotData, GuildState, QueuedTrack};

const RADIO_FETCH_LIMIT: usize = 10;
const MAX_ERROR_LEN: usize = 350;

/// Find the caller's voice channel from `ctx.guild()`, verify bot permissions,
/// and join (or reuse) the Songbird voice connection.
pub async fn join_caller_vc(
    ctx: Context<'_>,
    guild_id: GuildId,
    user_id: UserId,
) -> anyhow::Result<Arc<Mutex<Call>>> {
    let channel_id = {
        let guild = ctx
            .guild()
            .ok_or_else(|| anyhow::anyhow!("This command can only be used inside a server."))?;

        let channel_id = guild
            .voice_states
            .get(&user_id)
            .and_then(|vs| vs.channel_id)
            .ok_or_else(|| anyhow::anyhow!("You need to be in a voice channel first."))?;

        let channel = guild.channels.get(&channel_id).ok_or_else(|| {
            anyhow::anyhow!("Could not find your voice channel in the server cache.")
        })?;

        let bot_id = ctx.cache().current_user().id;
        if let Some(bot_member) = guild.members.get(&bot_id) {
            let perms = guild.user_permissions_in(channel, bot_member);
            if !perms.view_channel() {
                anyhow::bail!("I don't have permission to view <#{channel_id}>.");
            }
            if !perms.connect() {
                anyhow::bail!("I'm missing the **Connect** permission for <#{channel_id}>.");
            }
            if !perms.speak() {
                anyhow::bail!("I'm missing the **Speak** permission for <#{channel_id}>.");
            }
        }

        channel_id
    };

    let songbird = songbird::get(ctx.serenity_context())
        .await
        .ok_or_else(|| anyhow::anyhow!("Voice client is not initialized."))?;

    if let Some(call) = songbird.get(guild_id) {
        let current_channel = { call.lock().await.current_channel() };
        if current_channel == Some(channel_id.into()) {
            return Ok(call);
        }
    }

    songbird
        .join(guild_id, channel_id)
        .await
        .map_err(|err| anyhow::anyhow!("Failed to join <#{channel_id}>: {err}"))
}

/// Start playback immediately if idle, or append `tracks` to the guild queue.
///
/// Returns `Ok(true)` if the first track started playing immediately, or
/// `Ok(false)` if all tracks were appended behind an active track.
pub async fn enqueue_tracks(
    guild_id: GuildId,
    songbird: Arc<Songbird>,
    data: Arc<BotData>,
    http: Arc<Http>,
    text_channel: ChannelId,
    tracks: Vec<QueuedTrack>,
) -> anyhow::Result<bool> {
    if tracks.is_empty() {
        anyhow::bail!("No playable tracks were provided.");
    }

    let guild_state = data.guild_state(guild_id);
    let mut state = guild_state.lock().await;
    if let Some(task) = state.idle_task.take() {
        task.abort();
    }
    state.text_channel = Some(text_channel);

    if state.current.is_none() {
        let mut iter = tracks.into_iter();
        let first = iter.next().expect("tracks verified non-empty");
        state.enqueue_many(iter);
        start_track_locked(
            &mut state,
            guild_id,
            &songbird,
            &data,
            &http,
            Some(text_channel),
            first,
        )
        .await?;
        Ok(true)
    } else {
        state.enqueue_many(tracks);
        Ok(false)
    }
}

/// Start playing `queued` immediately on the guild's Songbird [`Call`],
/// storing it in `GuildState::current`, cancelling any idle timer, and
/// attaching `TrackEndHandler` and `TrackErrorHandler`.
pub async fn start_track(
    guild_id: GuildId,
    songbird: Arc<Songbird>,
    data: Arc<BotData>,
    http: Arc<Http>,
    text_channel: Option<ChannelId>,
    queued: QueuedTrack,
) -> anyhow::Result<()> {
    let guild_state = data.guild_state(guild_id);
    let mut state = guild_state.lock().await;
    start_track_locked(
        &mut state,
        guild_id,
        &songbird,
        &data,
        &http,
        text_channel,
        queued,
    )
    .await
}

async fn start_track_locked(
    state: &mut MutexGuard<'_, GuildState>,
    guild_id: GuildId,
    songbird: &Arc<Songbird>,
    data: &Arc<BotData>,
    http: &Arc<Http>,
    text_channel: Option<ChannelId>,
    queued: QueuedTrack,
) -> anyhow::Result<()> {
    let call = songbird
        .get(guild_id)
        .ok_or_else(|| anyhow::anyhow!("Not connected to a voice channel."))?;

    if let Some(task) = state.idle_task.take() {
        task.abort();
    }
    if text_channel.is_some() {
        state.text_channel = text_channel;
    }

    let volume = state.volume;
    let effective_text_channel = state.text_channel;
    let compose = YtmCompose::new(
        data.api.clone(),
        queued.track.clone(),
        queued.start_at,
        data.config.sponsorblock_enabled,
    );

    let handle = {
        let mut handler = call.lock().await;
        handler.play_input(compose.into())
    };

    if let Err(err) = handle.set_volume(volume) {
        tracing::warn!(%guild_id, "failed to apply guild volume {volume}: {err:?}");
    }

    // Store `current` before registering events so `TrackEndHandler` always sees it.
    state.current = Some(ActiveTrack::new(queued.clone(), handle.clone()));

    if let Err(err) = handle.add_event(
        Event::Track(TrackEvent::End),
        TrackEndHandler {
            guild_id,
            songbird: songbird.clone(),
            data: data.clone(),
            http: http.clone(),
        },
    ) {
        tracing::warn!(%guild_id, "failed to attach TrackEndHandler: {err:?}");
    }

    if let Err(err) = handle.add_event(
        Event::Track(TrackEvent::Error),
        TrackErrorHandler {
            guild_id,
            text_channel: effective_text_channel,
            http: http.clone(),
            track_title: queued.track.title,
        },
    ) {
        tracing::warn!(%guild_id, "failed to attach TrackErrorHandler: {err:?}");
    }

    Ok(())
}

fn schedule_idle_disconnect_locked(
    state: &mut MutexGuard<'_, GuildState>,
    guild_id: GuildId,
    songbird: Arc<Songbird>,
    data: Arc<BotData>,
    http: Arc<Http>,
    text_channel: Option<ChannelId>,
) {
    if let Some(old) = state.idle_task.take() {
        old.abort();
    }

    let timeout_secs = data.config.idle_timeout_secs;
    if timeout_secs == 0 || songbird.get(guild_id).is_none() {
        return;
    }

    let task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(timeout_secs)).await;

        let should_leave = {
            let guild_state = data.guild_state(guild_id);
            let mut state = guild_state.lock().await;
            state.idle_task = None;
            state.current.is_none() && state.queue.is_empty()
        };

        if !should_leave {
            return;
        }

        if songbird.get(guild_id).is_none() {
            return;
        }

        tracing::info!(%guild_id, timeout_secs, "leaving voice channel after idle timeout");
        if let Err(err) = songbird.remove(guild_id).await {
            tracing::warn!(%guild_id, "failed to leave voice channel on idle timeout: {err:?}");
            return;
        }

        if let Some(channel_id) = text_channel
            && let Err(err) = channel_id
                .say(
                    &http,
                    format!("Left the voice channel after {timeout_secs}s of inactivity."),
                )
                .await
        {
            tracing::debug!(%channel_id, "failed to send idle disconnect notice: {err:?}");
        }
    });

    state.idle_task = Some(task);
}

struct TrackEndHandler {
    guild_id: GuildId,
    songbird: Arc<Songbird>,
    data: Arc<BotData>,
    http: Arc<Http>,
}

#[async_trait]
impl EventHandler for TrackEndHandler {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        let EventContext::Track(tracks) = ctx else {
            return None;
        };

        for &(track_state, handle) in *tracks {
            let ended_uuid = handle.uuid();
            let was_errored = matches!(track_state.playing, PlayMode::Errored(_));
            let was_stopped = matches!(track_state.playing, PlayMode::Stop);

            let guild_state = self.data.guild_state(self.guild_id);
            let (ended_queued, next_opt, autoplay_radio, text_channel) = {
                let mut state = guild_state.lock().await;
                let Some(active) = state.current.as_ref() else {
                    continue;
                };
                if active.uuid != ended_uuid {
                    continue;
                }
                let ended = active.queued.clone();
                let next = state.pop_next_on_end(ended_uuid, was_errored || was_stopped);
                (ended, next, state.autoplay_radio, state.text_channel)
            };

            if let Some(next) = next_opt {
                if let Err(err) = start_track(
                    self.guild_id,
                    self.songbird.clone(),
                    self.data.clone(),
                    self.http.clone(),
                    text_channel,
                    next,
                )
                .await
                {
                    tracing::error!(guild_id = %self.guild_id, "failed to start next track: {err:#}");
                }
                continue;
            }

            if autoplay_radio && !was_errored && self.songbird.get(self.guild_id).is_some() {
                match ytm::radio(
                    &self.data.api,
                    &ended_queued.track.id,
                    None,
                    false,
                    RADIO_FETCH_LIMIT,
                )
                .await
                {
                    Ok(radio_tracks) => {
                        let next_radio = radio_tracks
                            .into_iter()
                            .find(|t| t.id != ended_queued.track.id)
                            .map(|track| QueuedTrack {
                                track,
                                requester: ended_queued.requester,
                                start_at: None,
                            });

                        if let Some(radio_track) = next_radio {
                            let mut state = guild_state.lock().await;
                            if state.current.is_none()
                                && state.queue.is_empty()
                                && state.autoplay_radio
                                && self.songbird.get(self.guild_id).is_some()
                            {
                                state.enqueue(radio_track);
                                if let Some(queued) = state.queue.pop_front()
                                    && let Err(err) = start_track_locked(
                                        &mut state,
                                        self.guild_id,
                                        &self.songbird,
                                        &self.data,
                                        &self.http,
                                        text_channel,
                                        queued,
                                    )
                                    .await
                                {
                                    tracing::error!(
                                        guild_id = %self.guild_id,
                                        "failed to start autoplay radio track: {err:#}"
                                    );
                                    schedule_idle_disconnect_locked(
                                        &mut state,
                                        self.guild_id,
                                        self.songbird.clone(),
                                        self.data.clone(),
                                        self.http.clone(),
                                        text_channel,
                                    );
                                }
                                continue;
                            }
                        }
                    }
                    Err(err) => {
                        tracing::warn!(
                            guild_id = %self.guild_id,
                            track_id = %ended_queued.track.id,
                            "autoplay radio lookup failed: {err:#}"
                        );
                    }
                }
            }

            let mut state = guild_state.lock().await;
            if state.current.is_none() && state.queue.is_empty() {
                schedule_idle_disconnect_locked(
                    &mut state,
                    self.guild_id,
                    self.songbird.clone(),
                    self.data.clone(),
                    self.http.clone(),
                    text_channel,
                );
            }
        }

        None
    }
}

struct TrackErrorHandler {
    guild_id: GuildId,
    text_channel: Option<ChannelId>,
    http: Arc<Http>,
    track_title: String,
}

#[async_trait]
impl EventHandler for TrackErrorHandler {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        let EventContext::Track(tracks) = ctx else {
            return None;
        };

        for &(track_state, _handle) in *tracks {
            let detail = match &track_state.playing {
                PlayMode::Errored(err) => format!("{err:?}"),
                other => format!("{other:?}"),
            };

            tracing::error!(
                guild_id = %self.guild_id,
                track = %self.track_title,
                "track playback error: {detail}"
            );

            if let Some(channel_id) = self.text_channel {
                let summary = truncate_chars(&detail, MAX_ERROR_LEN);
                let msg = format!("Could not play **{}**: {summary}", self.track_title);
                if let Err(err) = channel_id.say(&self.http, msg).await {
                    tracing::warn!(%channel_id, "failed to send track error message: {err:?}");
                }
            }
        }

        None
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}
