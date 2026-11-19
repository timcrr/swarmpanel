use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

const MAX_ENTRIES: usize = 1000;

#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub id: u64,
    pub ts: String,
    pub level: &'static str,
    pub target: String,
    pub message: String,
}

struct Store {
    entries: Mutex<VecDeque<LogEntry>>,
    next_id: AtomicU64,
}

fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(|| Store {
        entries: Mutex::new(VecDeque::new()),
        next_id: AtomicU64::new(1),
    })
}

fn push(level: &'static str, target: &str, message: String) {
    let store = store();
    let id = store.next_id.fetch_add(1, Ordering::Relaxed);
    let entry = LogEntry {
        id,
        ts: chrono::Utc::now().to_rfc3339(),
        level,
        target: target.to_string(),
        message,
    };
    let mut entries = store
        .entries
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if entries.len() >= MAX_ENTRIES {
        entries.pop_front();
    }
    entries.push_back(entry);
}

/// Returns up to `limit` entries with `id > after`, oldest first.
pub fn recent(after: u64, limit: usize) -> Vec<LogEntry> {
    let store = store();
    let entries = store
        .entries
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut items: Vec<LogEntry> = entries
        .iter()
        .filter(|entry| entry.id > after)
        .cloned()
        .collect();
    if items.len() > limit {
        let skip = items.len() - limit;
        items.drain(0..skip);
    }
    items
}

#[derive(Default)]
struct FieldVisitor {
    message: Option<String>,
    fields: Vec<String>,
}

impl FieldVisitor {
    fn record(&mut self, field: &Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.fields.push(format!("{}={}", field.name(), value));
        }
    }

    fn finish(self) -> String {
        let mut out = self.fields.join(" ");
        if let Some(message) = self.message {
            if out.is_empty() {
                out = message;
            } else {
                out.push_str(" · ");
                out.push_str(&message);
            }
        }
        out
    }
}

impl Visit for FieldVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record(field, format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.record(field, value.to_string());
    }
}

/// Captures INFO/WARN/ERROR events into the in-memory ring buffer exposed by
/// `GET /api/logs`. DEBUG/TRACE are ignored to keep the page readable.
pub struct CaptureLayer;

impl<S: Subscriber> Layer<S> for CaptureLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let level = match *metadata.level() {
            Level::ERROR => "error",
            Level::WARN => "warn",
            Level::INFO => "info",
            _ => return,
        };
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        push(level, metadata.target(), visitor.finish());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_entries_and_paginates_by_id() {
        push("info", "test", "hello from test".to_string());
        let entries = recent(0, 1000);
        let last = entries.last().expect("log entry");
        assert_eq!(last.message, "hello from test");
        assert!(recent(last.id, 1000).is_empty());
    }
}
