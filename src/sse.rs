//! Registry of the per-feed event channels and their replay buffers.
//!
//! ADR 0034 §11: the registry keys each channel by feed GUID, not by artist.
//! ADR 0037: no public route reads the registry.
//!
//! The registry holds memory only for a feed that has a listener, or that had
//! one in the last [`SSE_IDLE_RETENTION`]. An event for each other feed is
//! dropped, because no client can ask for its replay.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::broadcast;

/// Broadcast channel capacity per feed channel.
const SSE_CHANNEL_CAPACITY: usize = 256;

/// Maximum number of recent events kept per feed for `Last-Event-ID` replay.
const SSE_RING_BUFFER_SIZE: usize = 100;

/// Maximum number of unique feed entries in the registry.
/// Prevents unbounded memory growth from attackers creating channels for
/// fabricated feed GUIDs. 10,000 is generous for any legitimate deployment.
const MAX_SSE_REGISTRY_FEEDS: usize = 10_000;

/// Maximum number of concurrent SSE connections across the server.
/// Each SSE connection holds a long-lived tokio task polling at 100ms intervals.
/// Without a cap, an attacker can exhaust server resources with persistent connections.
const MAX_SSE_CONNECTIONS: usize = 1_000;

/// Maximum estimated size of all replay buffers together, in bytes.
pub const MAX_SSE_REPLAY_BYTES: usize = 16 * 1024 * 1024;

/// Time that a feed with no listener keeps its channel and its replay buffer,
/// so that a client can connect again and read the events that it missed.
const SSE_IDLE_RETENTION: Duration = Duration::from_mins(5);

/// Minimum time between two searches for idle feeds.
const SSE_IDLE_CHECK_INTERVAL: Duration = Duration::from_mins(1);

/// A single SSE frame delivered to subscribers following a feed (ADR 0034
/// §11).
#[derive(Clone, Debug, Serialize)]
pub struct SseFrame {
    /// Event type, e.g. `"track_upserted"`, `"feed_upserted"`.
    pub event_type: String,
    /// The subject entity GUID (`track_guid`, `feed_guid`, etc.).
    pub subject_guid: String,
    /// Full event payload as JSON.
    pub payload: serde_json::Value,
    /// Monotonically increasing sequence number (primary key in `events` table).
    /// Used as the SSE `id:` field for unambiguous `Last-Event-ID` replay.
    pub seq: i64,
}

/// A frame of a replay buffer with its estimated size.
struct StoredFrame {
    frame: SseFrame,
    bytes: usize,
}

/// The channel and the replay buffer of one feed.
struct FeedChannel {
    sender: broadcast::Sender<SseFrame>,
    replay: VecDeque<StoredFrame>,
    /// The time when the registry first saw this feed with no listener.
    idle_since: Option<Instant>,
}

impl FeedChannel {
    fn has_listener(&self) -> bool {
        self.sender.receiver_count() > 0
    }

    /// Removes the oldest frame and returns its estimated size.
    fn drop_oldest(&mut self) -> usize {
        let bytes = self.replay.pop_front().map_or(0, |stored| stored.bytes);
        if self.replay.len() < self.replay.capacity() / 4 {
            self.replay.shrink_to(self.replay.len() * 2);
        }
        bytes
    }
}

#[derive(Default)]
struct Channels {
    /// `feed_guid` -> channel of that feed.
    feeds: HashMap<String, FeedChannel>,
    /// Estimated size of the frames in all replay buffers.
    replay_bytes: usize,
    last_idle_check: Option<Instant>,
}

impl Channels {
    /// Removes each feed that had no listener for [`SSE_IDLE_RETENTION`].
    fn remove_idle(&mut self, now: Instant) {
        let checked_recently = self
            .last_idle_check
            .is_some_and(|last| now.duration_since(last) < SSE_IDLE_CHECK_INTERVAL);
        if checked_recently {
            return;
        }
        self.last_idle_check = Some(now);
        let mut removed_bytes = 0;
        self.feeds.retain(|_, channel| {
            if channel.has_listener() {
                channel.idle_since = None;
                return true;
            }
            let idle_since = *channel.idle_since.get_or_insert(now);
            let keep = now.duration_since(idle_since) < SSE_IDLE_RETENTION;
            if !keep {
                removed_bytes += channel.replay.iter().map(|s| s.bytes).sum::<usize>();
            }
            keep
        });
        self.replay_bytes -= removed_bytes;
    }

    /// Drops the oldest frames until the replay buffers are in their limit.
    /// A feed with no listener loses its frames first.
    fn enforce_byte_limit(&mut self) {
        while self.replay_bytes > MAX_SSE_REPLAY_BYTES {
            let oldest = self
                .feeds
                .values_mut()
                .filter(|channel| !channel.replay.is_empty())
                .min_by_key(|channel| {
                    let seq = channel.replay.front().map(|stored| stored.frame.seq);
                    (channel.has_listener(), seq)
                });
            let Some(channel) = oldest else {
                return;
            };
            self.replay_bytes -= channel.drop_oldest();
        }
    }
}

/// Registry managing per-feed broadcast channels and replay buffers for SSE.
// CRIT-03 Debug — 2026-03-13
#[derive(Default)]
pub struct SseRegistry {
    channels: Mutex<Channels>,
    /// Current number of active SSE connections (for connection cap enforcement).
    active_connections: AtomicUsize,
}

impl std::fmt::Debug for SseRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SseRegistry")
            .field("feed_count", &self.feed_count())
            .field("replay_bytes", &self.replay_bytes())
            .field("active_connections", &self.active_connections())
            .finish_non_exhaustive()
    }
}

impl SseRegistry {
    /// Creates a new empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Channels> {
        self.channels.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the current number of active SSE connections.
    #[must_use]
    pub fn active_connections(&self) -> usize {
        self.active_connections.load(Ordering::Relaxed)
    }

    /// Attempts to acquire an SSE connection slot. Returns `true` if the
    /// connection is allowed, `false` if the maximum has been reached.
    // Issue #23 atomic TOCTOU fix — 2026-03-13
    pub fn try_acquire_connection(&self) -> bool {
        self.active_connections
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current < MAX_SSE_CONNECTIONS).then(|| current + 1)
            })
            .is_ok()
    }

    /// Releases an SSE connection slot when a client disconnects.
    pub fn release_connection(&self) {
        self.active_connections.fetch_sub(1, Ordering::Relaxed);
    }

    /// Returns the number of unique feed entries in the registry.
    #[must_use]
    pub fn feed_count(&self) -> usize {
        self.lock().feeds.len()
    }

    /// Returns the estimated size of all replay buffers together, in bytes.
    /// It is never more than [`MAX_SSE_REPLAY_BYTES`].
    #[must_use]
    pub fn replay_bytes(&self) -> usize {
        self.lock().replay_bytes
    }

    /// Returns a broadcast receiver for the given feed. Creates the channel
    /// if it does not yet exist. Returns `None` if the registry is full and
    /// the feed is not already tracked.
    pub fn subscribe(&self, feed_guid: &str) -> Option<broadcast::Receiver<SseFrame>> {
        self.subscribe_at(feed_guid, Instant::now())
    }

    fn subscribe_at(&self, feed_guid: &str, now: Instant) -> Option<broadcast::Receiver<SseFrame>> {
        let mut channels = self.lock();
        channels.remove_idle(now);
        if let Some(channel) = channels.feeds.get_mut(feed_guid) {
            channel.idle_since = None;
            return Some(channel.sender.subscribe());
        }
        if channels.feeds.len() >= MAX_SSE_REGISTRY_FEEDS {
            return None;
        }
        let (sender, receiver) = broadcast::channel(SSE_CHANNEL_CAPACITY);
        let channel = FeedChannel {
            sender,
            replay: VecDeque::new(),
            idle_since: None,
        };
        channels.feeds.insert(feed_guid.to_string(), channel);
        drop(channels);
        Some(receiver)
    }

    /// Returns `true` when the registry keeps the events of `feed_guid`. A
    /// caller can then skip the work of a frame that nobody can read.
    #[must_use]
    pub fn is_tracked(&self, feed_guid: &str) -> bool {
        let mut channels = self.lock();
        channels.remove_idle(Instant::now());
        channels.feeds.contains_key(feed_guid)
    }

    /// Sends a frame to the listeners of `feed_guid` and keeps it for replay.
    /// Does nothing when the registry does not track the feed.
    pub fn publish(&self, feed_guid: &str, frame: SseFrame) {
        self.publish_at(feed_guid, frame, Instant::now());
    }

    fn publish_at(&self, feed_guid: &str, frame: SseFrame, now: Instant) {
        let mut guard = self.lock();
        let channels = &mut *guard;
        channels.remove_idle(now);
        let Some(channel) = channels.feeds.get_mut(feed_guid) else {
            return;
        };
        if channel.has_listener() {
            // An error means that the last listener left. The replay buffer
            // keeps the frame for its return.
            let _ = channel.sender.send(frame.clone());
        }
        if channel.replay.len() >= SSE_RING_BUFFER_SIZE {
            channels.replay_bytes -= channel.drop_oldest();
        }
        let bytes = estimated_frame_bytes(&frame);
        channel.replay.push_back(StoredFrame { frame, bytes });
        channels.replay_bytes += bytes;
        channels.enforce_byte_limit();
    }

    /// Returns cloned recent events for replay (bounded by
    /// `SSE_RING_BUFFER_SIZE` and [`MAX_SSE_REPLAY_BYTES`]).
    #[must_use]
    pub fn recent_events(&self, feed_guid: &str) -> Vec<SseFrame> {
        self.lock()
            .feeds
            .get(feed_guid)
            .map(|channel| channel.replay.iter().map(|s| s.frame.clone()).collect())
            .unwrap_or_default()
    }
}

/// Estimates the memory of a stored frame, not the length of its JSON text.
fn estimated_frame_bytes(frame: &SseFrame) -> usize {
    size_of::<StoredFrame>()
        + frame.event_type.capacity()
        + frame.subject_guid.capacity()
        + estimated_heap_bytes(&frame.payload)
}

fn estimated_heap_bytes(value: &serde_json::Value) -> usize {
    use serde_json::Value;
    /// A map allocates its entries in nodes of 11 places. A node that a split
    /// made holds about 6 entries.
    const ENTRIES_PER_NODE: usize = 6;
    const NODE_BYTES: usize = 11 * (size_of::<String>() + size_of::<Value>());
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => 0,
        Value::String(text) => text.capacity(),
        Value::Array(items) => {
            items.capacity() * size_of::<Value>()
                + items.iter().map(estimated_heap_bytes).sum::<usize>()
        }
        Value::Object(map) => {
            map.len().div_ceil(ENTRIES_PER_NODE) * NODE_BYTES
                + map
                    .iter()
                    .map(|(key, value)| key.capacity() + estimated_heap_bytes(value))
                    .sum::<usize>()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = "feed-1";

    fn frame(seq: i64) -> SseFrame {
        SseFrame {
            event_type: "feed_upserted".to_string(),
            subject_guid: FEED.to_string(),
            payload: serde_json::json!({ "n": seq }),
            seq,
        }
    }

    fn seqs(registry: &SseRegistry) -> Vec<i64> {
        registry.recent_events(FEED).iter().map(|f| f.seq).collect()
    }

    #[test]
    fn a_listener_that_comes_back_in_time_gets_the_events_it_missed() {
        let registry = SseRegistry::new();
        let start = Instant::now();
        let listener = registry.subscribe_at(FEED, start);
        registry.publish_at(FEED, frame(1), start);
        drop(listener);
        registry.publish_at(FEED, frame(2), start + Duration::from_mins(2));
        let again = registry.subscribe_at(FEED, start + Duration::from_mins(4));
        assert!(again.is_some());
        assert_eq!(seqs(&registry), [1, 2]);
    }

    #[test]
    fn a_feed_with_no_listener_is_removed_after_the_retention() {
        let registry = SseRegistry::new();
        let start = Instant::now();
        drop(registry.subscribe_at(FEED, start));
        registry.publish_at(FEED, frame(1), start + Duration::from_mins(1));
        assert_eq!(registry.feed_count(), 1);
        registry.publish_at("other", frame(2), start + Duration::from_mins(7));
        assert_eq!(registry.feed_count(), 0);
        assert_eq!(registry.replay_bytes(), 0);
    }

    #[test]
    fn a_feed_with_a_listener_is_never_removed_as_idle() {
        let registry = SseRegistry::new();
        let start = Instant::now();
        let _listener = registry.subscribe_at(FEED, start);
        registry.publish_at(FEED, frame(1), start);
        registry.publish_at(FEED, frame(2), start + Duration::from_hours(24));
        assert_eq!(seqs(&registry), [1, 2]);
    }

    #[test]
    fn the_byte_limit_takes_the_frames_of_a_feed_with_no_listener_first() {
        let registry = SseRegistry::new();
        let start = Instant::now();
        let _listener = registry.subscribe_at(FEED, start);
        registry.publish_at(FEED, frame(1), start);
        drop(registry.subscribe_at("left", start));
        for seq in 2..40 {
            let mut large = frame(seq);
            large.payload = serde_json::Value::String("x".repeat(1024 * 1024));
            registry.publish_at("left", large, start);
        }
        assert!(registry.replay_bytes() <= MAX_SSE_REPLAY_BYTES);
        assert!(registry.recent_events("left").len() < 38);
        assert_eq!(seqs(&registry), [1]);
    }
}
