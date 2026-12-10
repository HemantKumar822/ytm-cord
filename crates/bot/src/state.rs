//! Shared bot data and single-source-of-truth per-guild playback queue state.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use rand::seq::SliceRandom;
use serenity::model::id::{ChannelId, GuildId, UserId};
use songbird::tracks::TrackHandle;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::RuntimeStatus;
use crate::config::BotConfig;

/// Repeat behavior for a guild's queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoopMode {
    #[default]
    Off,
    Track,
    Queue,
}

/// Lightweight track metadata stored in [`GuildState::queue`] until playback starts.
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedTrack {
    pub track: ytm_engine::model::Track,
    pub requester: UserId,
    pub start_at: Option<Duration>,
}

/// Currently playing track alongside its Songbird control handle and unique ID.
#[derive(Clone, Debug)]
pub struct ActiveTrack {
    pub queued: QueuedTrack,
    pub handle: TrackHandle,
    pub started_at: Instant,
    pub uuid: Uuid,
}

impl ActiveTrack {
    /// Construct an [`ActiveTrack`] using `handle.uuid()` and `Instant::now()`.
    pub fn new(queued: QueuedTrack, handle: TrackHandle) -> Self {
        let uuid = handle.uuid();
        Self {
            queued,
            handle,
            started_at: Instant::now(),
            uuid,
        }
    }
}

/// Single-source-of-truth playback state for one Discord guild.
pub struct GuildState {
    pub queue: VecDeque<QueuedTrack>,
    pub current: Option<ActiveTrack>,
    pub loop_mode: LoopMode,
    pub autoplay_radio: bool,
    pub volume: f32,
    pub text_channel: Option<ChannelId>,
    pub idle_task: Option<JoinHandle<()>>,
    pending_skip: Option<Uuid>,
}

impl Default for GuildState {
    fn default() -> Self {
        Self::new(1.0)
    }
}

impl GuildState {
    /// Create a fresh guild state with the configured initial volume.
    pub fn new(volume: f32) -> Self {
        Self {
            queue: VecDeque::new(),
            current: None,
            loop_mode: LoopMode::Off,
            autoplay_radio: false,
            volume,
            text_channel: None,
            idle_task: None,
            pending_skip: None,
        }
    }

    /// Append a single track to the back of the upcoming queue.
    pub fn enqueue(&mut self, track: QueuedTrack) {
        self.queue.push_back(track);
    }

    /// Append multiple tracks to the back of the upcoming queue in order.
    pub fn enqueue_many<I>(&mut self, tracks: I)
    where
        I: IntoIterator<Item = QueuedTrack>,
    {
        self.queue.extend(tracks);
    }

    /// Advance the queue when Songbird reports that track `ended_uuid` ended.
    ///
    /// Returns `None` without mutating `queue` if `ended_uuid` does not match
    /// `self.current` (preventing stale `TrackEvent::End` events after `/stop`
    /// or rapid `/skip` from advancing or restarting playback).
    pub fn pop_next_on_end(&mut self, ended_uuid: Uuid, was_skipped: bool) -> Option<QueuedTrack> {
        let matches_current = self
            .current
            .as_ref()
            .is_some_and(|active| active.uuid == ended_uuid);
        if !matches_current {
            return None;
        }

        let finished = self.current.take()?;
        let skipped = if self.pending_skip == Some(ended_uuid) {
            self.pending_skip = None;
            true
        } else {
            was_skipped
        };

        if !skipped {
            match self.loop_mode {
                LoopMode::Off => {}
                LoopMode::Track => self.queue.push_front(finished.queued),
                LoopMode::Queue => self.queue.push_back(finished.queued),
            }
        }

        self.queue.pop_front()
    }

    /// Prepare to skip the current track (and `count - 1` upcoming tracks).
    ///
    /// Marks `current.uuid` as skipped so [`Self::pop_next_on_end`] will not
    /// re-queue it under `LoopMode::Track` or `LoopMode::Queue`, and returns
    /// the active [`TrackHandle`] so the caller can invoke `handle.stop()`.
    pub fn skip(&mut self, count: usize) -> Option<TrackHandle> {
        let active = self.current.as_ref()?;
        let drop_upcoming = count.saturating_sub(1);
        for _ in 0..drop_upcoming {
            if self.queue.pop_front().is_none() {
                break;
            }
        }
        self.pending_skip = Some(active.uuid);
        Some(active.handle.clone())
    }

    /// Remove the track at `one_based_pos` (1 = first upcoming track).
    pub fn remove(&mut self, one_based_pos: usize) -> Option<QueuedTrack> {
        let idx = one_based_pos.checked_sub(1)?;
        self.queue.remove(idx)
    }

    /// Shuffle upcoming tracks in `self.queue` while leaving `self.current` untouched.
    pub fn shuffle(&mut self) {
        let mut rng = rand::thread_rng();
        self.queue.make_contiguous().shuffle(&mut rng);
    }

    /// Clear all upcoming tracks and return how many were removed.
    pub fn clear_upcoming(&mut self) -> usize {
        let removed = self.queue.len();
        self.queue.clear();
        removed
    }

    /// Clear the upcoming queue, abort any idle timer, and clear/return the active handle.
    ///
    /// Any subsequent delayed `TrackEvent::End` for the stopped track will see
    /// `current == None` and will not advance the queue.
    pub fn stop(&mut self) -> Option<TrackHandle> {
        self.queue.clear();
        self.pending_skip = None;
        if let Some(task) = self.idle_task.take() {
            task.abort();
        }
        self.current.take().map(|active| active.handle)
    }
}

/// Callback invoked when the bot's gateway status or joined server list updates.
pub type StatusCallback = Arc<dyn Fn(RuntimeStatus) + Send + Sync>;

/// Global bot state shared across Poise commands and Songbird event handlers.
pub struct BotData {
    pub api: Arc<ytm_engine::Api>,
    pub guilds: DashMap<GuildId, Arc<Mutex<GuildState>>>,
    pub config: BotConfig,
    pub guild_names: DashMap<GuildId, String>,
    pub app_identity: std::sync::Mutex<(String, String)>,
    pub status_cb: std::sync::Mutex<Option<StatusCallback>>,
}

impl BotData {
    /// Initialize shared bot state from a validated [`BotConfig`].
    pub fn new(config: BotConfig) -> Self {
        let api = Arc::new(ytm_engine::Api::new(config.ytm_data_dir.as_deref()));
        Self {
            api,
            guilds: DashMap::new(),
            config,
            guild_names: DashMap::new(),
            app_identity: std::sync::Mutex::new((String::new(), String::new())),
            status_cb: std::sync::Mutex::new(None),
        }
    }

    /// Collect sorted joined server names and emit [`RuntimeStatus::Online`] if ready.
    pub fn emit_online_status(&self, min_count: usize) {
        let (bot_name, app_id) = {
            let guard = self.app_identity.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        if app_id.is_empty() {
            return;
        }
        let mut guilds: Vec<String> = self
            .guild_names
            .iter()
            .map(|entry| entry.value().clone())
            .collect();
        guilds.sort_unstable();
        let guild_count = guilds.len().max(min_count);
        if let Some(cb) = self
            .status_cb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            cb(RuntimeStatus::Online {
                bot_name,
                app_id,
                guild_count,
                guilds,
            });
        }
    }

    /// Get or initialize the per-guild state mutex.
    pub fn guild_state(&self, guild_id: GuildId) -> Arc<Mutex<GuildState>> {
        self.guilds
            .entry(guild_id)
            .or_insert_with(|| Arc::new(Mutex::new(GuildState::new(self.config.default_volume))))
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use songbird::driver::Driver;
    use ytm_engine::model::Track;

    use super::*;

    fn dummy_track(id: &str) -> QueuedTrack {
        QueuedTrack {
            track: Track {
                id: id.to_owned(),
                title: format!("Title {id}"),
                ..Default::default()
            },
            requester: UserId::new(42),
            start_at: None,
        }
    }

    fn dummy_active(driver: &mut Driver, id: &str) -> ActiveTrack {
        let handle = driver.play_input(Vec::<u8>::new().into());
        ActiveTrack::new(dummy_track(id), handle)
    }

    #[tokio::test]
    async fn enqueue_remove_shuffle_and_clear_behave_correctly() {
        let mut state = GuildState::new(0.8);
        state.enqueue(dummy_track("a"));
        state.enqueue_many([dummy_track("b"), dummy_track("c"), dummy_track("d")]);
        assert_eq!(state.queue.len(), 4);

        assert!(state.remove(0).is_none());
        assert!(state.remove(5).is_none());
        let removed = state.remove(2).unwrap();
        assert_eq!(removed.track.id, "b");
        assert_eq!(
            state
                .queue
                .iter()
                .map(|q| q.track.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "c", "d"]
        );

        state.shuffle();
        assert_eq!(state.queue.len(), 3);

        assert_eq!(state.clear_upcoming(), 3);
        assert!(state.queue.is_empty());
    }

    #[tokio::test]
    async fn loop_modes_and_was_skipped_on_end() {
        let mut driver = Driver::default();

        // LoopMode::Off advances cleanly.
        let mut state = GuildState::default();
        let active1 = dummy_active(&mut driver, "t1");
        let uuid1 = active1.uuid;
        state.current = Some(active1);
        state.enqueue(dummy_track("t2"));

        let next = state.pop_next_on_end(uuid1, false).unwrap();
        assert_eq!(next.track.id, "t2");
        assert!(state.queue.is_empty());

        // LoopMode::Track replays current unless skipped.
        let active2 = dummy_active(&mut driver, "t2");
        let uuid2 = active2.uuid;
        state.current = Some(active2);
        state.enqueue(dummy_track("t3"));
        state.loop_mode = LoopMode::Track;

        let next = state.pop_next_on_end(uuid2, false).unwrap();
        assert_eq!(next.track.id, "t2");
        assert_eq!(state.queue.front().unwrap().track.id, "t3");

        // Manual skip bypasses LoopMode::Track.
        let active2_again = dummy_active(&mut driver, "t2");
        let uuid2_again = active2_again.uuid;
        state.current = Some(active2_again);
        let next = state.pop_next_on_end(uuid2_again, true).unwrap();
        assert_eq!(next.track.id, "t3");
        assert!(state.queue.is_empty());

        // LoopMode::Queue rotates current to the back unless skipped.
        let active3 = dummy_active(&mut driver, "t3");
        let uuid3 = active3.uuid;
        state.current = Some(active3);
        state.enqueue(dummy_track("t4"));
        state.loop_mode = LoopMode::Queue;

        let next = state.pop_next_on_end(uuid3, false).unwrap();
        assert_eq!(next.track.id, "t4");
        assert_eq!(state.queue.back().unwrap().track.id, "t3");
    }

    #[tokio::test]
    async fn skip_drops_upcoming_and_stale_uuid_never_advances() {
        let mut driver = Driver::default();
        let mut state = GuildState {
            loop_mode: LoopMode::Track,
            ..Default::default()
        };

        let active1 = dummy_active(&mut driver, "t1");
        let uuid1 = active1.uuid;
        state.current = Some(active1);
        state.enqueue_many([dummy_track("t2"), dummy_track("t3"), dummy_track("t4")]);

        // Skip 2: drops "t2" (count - 1 = 1) and returns handle for "t1".
        let handle = state.skip(2).unwrap();
        assert_eq!(handle.uuid(), uuid1);

        // Stale UUID must not advance or pop "t3".
        let stale_uuid = Uuid::new_v4();
        assert!(state.pop_next_on_end(stale_uuid, false).is_none());
        assert_eq!(state.current.as_ref().unwrap().uuid, uuid1);
        assert_eq!(state.queue.len(), 2);

        // Real end event sees pending_skip for uuid1 even if caller passes was_skipped=false.
        let next = state.pop_next_on_end(uuid1, false).unwrap();
        assert_eq!(next.track.id, "t3");
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.queue.front().unwrap().track.id, "t4");

        // After /stop, delayed End event for old track must not advance newly added items.
        let active3 = dummy_active(&mut driver, "t3");
        let uuid3 = active3.uuid;
        state.current = Some(active3);
        let stopped_handle = state.stop().unwrap();
        assert_eq!(stopped_handle.uuid(), uuid3);
        assert!(state.current.is_none());
        assert!(state.queue.is_empty());

        state.enqueue(dummy_track("new_after_stop"));
        assert!(state.pop_next_on_end(uuid3, false).is_none());
        assert_eq!(state.queue.len(), 1);
        assert_eq!(state.queue.front().unwrap().track.id, "new_after_stop");
    }
}
