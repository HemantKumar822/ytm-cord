//! In-memory ring buffer and `tracing` layer feeding simplified logs to the Control Center UI.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

const MAX_LOG_ENTRIES: usize = 160;

/// One simplified log/activity entry rendered in the Control Center log view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LogEntry {
    pub id: u64,
    pub ts_ms: u64,
    pub level: String,
    pub source: String,
    pub message: String,
}

type LogListener = Box<dyn Fn(&LogEntry) + Send + Sync>;

struct FeedState {
    next_id: u64,
    entries: VecDeque<LogEntry>,
    listener: Option<LogListener>,
}

impl Default for FeedState {
    fn default() -> Self {
        Self {
            next_id: 1,
            entries: VecDeque::with_capacity(MAX_LOG_ENTRIES),
            listener: None,
        }
    }
}

static FEED: OnceLock<Mutex<FeedState>> = OnceLock::new();

fn feed() -> &'static Mutex<FeedState> {
    FEED.get_or_init(|| Mutex::new(FeedState::default()))
}

/// Record a simplified entry directly into the feed and notify any active UI listener.
pub fn push_entry(level: &str, source: &str, message: impl Into<String>) {
    let message = message.into().trim().to_owned();
    if message.is_empty() {
        return;
    }

    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let mut guard = feed().lock().unwrap_or_else(|e| e.into_inner());
    let id = guard.next_id;
    guard.next_id = guard.next_id.saturating_add(1);

    let entry = LogEntry {
        id,
        ts_ms,
        level: level.to_owned(),
        source: source.to_owned(),
        message,
    };

    if guard.entries.len() >= MAX_LOG_ENTRIES {
        guard.entries.pop_front();
    }
    guard.entries.push_back(entry.clone());

    if let Some(ref listener) = guard.listener {
        listener(&entry);
    }
}

/// Return a snapshot of buffered recent log entries (oldest to newest).
pub fn recent_entries() -> Vec<LogEntry> {
    let guard = feed().lock().unwrap_or_else(|e| e.into_inner());
    guard.entries.iter().cloned().collect()
}

/// Clear all buffered log entries in the in-memory feed.
pub fn clear() {
    let mut guard = feed().lock().unwrap_or_else(|e| e.into_inner());
    guard.entries.clear();
}

/// Subscribe to new log entries arriving after startup (used by the desktop window).
pub fn set_listener(listener: impl Fn(&LogEntry) + Send + Sync + 'static) {
    let mut guard = feed().lock().unwrap_or_else(|e| e.into_inner());
    guard.listener = Some(Box::new(listener));
}

/// Custom `tracing_subscriber::Layer` capturing simplified app activity.
pub struct UiLogLayer;

pub fn layer() -> UiLogLayer {
    UiLogLayer
}

impl<S: Subscriber> Layer<S> for UiLogLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let level = *meta.level();
        let target = meta.target();

        let is_own = target.starts_with("ytm_cord") || target.starts_with("ytm_engine");
        if level == Level::TRACE || level == Level::DEBUG {
            return;
        }
        if !is_own && level > Level::WARN {
            return;
        }

        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);

        let message = visitor.format_line();
        if message.is_empty() {
            return;
        }

        let level_label = match level {
            Level::ERROR => "ERROR",
            Level::WARN => "WARN",
            _ => "INFO",
        };
        let source = simplify_target(target);
        push_entry(level_label, source, message);
    }
}

fn simplify_target(target: &str) -> &'static str {
    if target.contains("ytm_engine") {
        "ytm-engine"
    } else if target.contains("commands") || target.contains("player") {
        "player"
    } else if target.contains("audio_bridge") {
        "audio"
    } else if target.contains("setup") || target.contains("desktop_app") {
        "desktop"
    } else if target.contains("autostart") {
        "startup"
    } else if target.starts_with("ytm_cord") {
        "bot"
    } else if target.contains("serenity") || target.contains("songbird") {
        "discord"
    } else {
        "system"
    }
}

#[derive(Default)]
struct FieldVisitor {
    message: Option<String>,
    extras: Vec<(String, String)>,
}

impl FieldVisitor {
    fn format_line(self) -> String {
        let mut parts = Vec::new();
        if let Some(msg) = self.message
            && !msg.is_empty()
        {
            parts.push(msg);
        }
        if !self.extras.is_empty() {
            let meta = self
                .extras
                .into_iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(" · ");
            if parts.is_empty() {
                parts.push(meta);
            } else {
                parts.push(format!("({meta})"));
            }
        }
        parts.join(" ")
    }
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record_value(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let rendered = format!("{value:?}");
        let trimmed = rendered
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .map(ToOwned::to_owned)
            .unwrap_or(rendered);
        self.record_value(field.name(), trimmed);
    }
}

impl FieldVisitor {
    fn record_value(&mut self, name: &str, value: String) {
        if name == "message" {
            self.message = Some(value);
        } else if !name.starts_with("log.") {
            self.extras.push((name.to_owned(), value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifies_targets_and_formats_messages() {
        assert_eq!(simplify_target("ytm_cord::commands::playback"), "player");
        assert_eq!(simplify_target("ytm_engine::stream"), "ytm-engine");
        assert_eq!(simplify_target("serenity::gateway"), "discord");

        let visitor = FieldVisitor {
            message: Some("queued track".to_owned()),
            extras: vec![("title".to_owned(), "Around the World".to_owned())],
        };
        assert_eq!(
            visitor.format_line(),
            "queued track (title=Around the World)"
        );
    }

    #[test]
    fn pushes_and_clears_entries() {
        clear();
        push_entry("INFO", "bot", "connected to Discord");
        push_entry("WARN", "player", "empty voice channel");
        let list = recent_entries();
        assert!(list.len() >= 2);
        let last = list.last().unwrap();
        assert_eq!(last.level, "WARN");
        assert_eq!(last.source, "player");
        assert_eq!(last.message, "empty voice channel");
    }
}
