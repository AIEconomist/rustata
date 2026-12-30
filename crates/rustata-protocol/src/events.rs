//! Bounded, sequence-numbered session event ring.
//!
//! Every event gets a strictly increasing `seq` starting at 1. The ring keeps the newest
//! `capacity` events; a reader that falls behind sees `dropped: true` and resumes from the
//! oldest retained event instead of blocking the session worker. If it missed output, an output
//! event that says so stands in its place.
//!
//! A command that prints a lot would overrun every reader with one event per line. After the
//! first [`SEPARATE_OUTPUTS`] pieces of a request's output, [`EventRing::push_output`] therefore
//! joins what is printed within [`JOIN_WINDOW`] into one event.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{JSONRPC_VERSION, PROTOCOL_VERSION};

/// Pieces of output each request gets as events of their own before its output is joined.
const SEPARATE_OUTPUTS: usize = 64;
/// How long a joined output event takes more text.
const JOIN_WINDOW: Duration = Duration::from_millis(16);
/// Most text joined into one output event (a longer single piece is still sent whole).
const MAX_JOINED_BYTES: usize = 32 * 1024;
/// Most output text the ring keeps for readers that fall behind.
const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
/// Output text kept once a request is cancelled: over a slow connection the cancelled command is
/// only over for the user when everything before it was sent.
const MAX_CANCELLED_OUTPUT_BYTES: usize = 256 * 1024;
/// Stands in the output for the events a reader missed.
const MISSING_OUTPUT: &str =
    "\n(Some output is missing here: it was printed faster than it could be sent.)\n";

/// Kinds of session events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// Streamed command output: `{ "text": "..." }`.
    Output,
    /// Dataset, estimation or working-directory state changed after a request.
    StateChanged,
    /// A plot was recorded: `{ "plot": PlotSpec }`.
    PlotAdded,
    /// A request was interrupted by `session.cancel`.
    Cancelled,
    /// A request finished with a non-zero Stata return code.
    Error,
}

/// One event in the ring.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    /// Id of the request whose execution produced the event (null for out-of-band work).
    pub request_id: Value,
    pub kind: EventKind,
    pub data: Value,
}

impl Event {
    /// The JSON-RPC notification envelope transports push to subscribers.
    #[must_use]
    pub fn to_notification(&self) -> Value {
        serde_json::json!({
            "jsonrpc": JSONRPC_VERSION,
            "method": "event",
            "params": {
                "protocol_version": PROTOCOL_VERSION,
                "seq": self.seq,
                "request_id": self.request_id,
                "kind": self.kind,
                "data": self.data,
            }
        })
    }

    fn output_bytes(&self) -> usize {
        match self.data.get("text") {
            Some(Value::String(text)) if self.kind == EventKind::Output => text.len(),
            _ => 0,
        }
    }
}

/// A window of events returned by [`EventRing::since`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventBatch {
    pub events: Vec<Event>,
    /// Pass as `after` to continue reading.
    pub next_after: u64,
    /// Oldest retained `seq` (0 when the ring is empty).
    pub oldest_seq: u64,
    /// True when events after the requested cursor were already evicted. If output was among
    /// them, `events` starts with an output event that says so.
    pub dropped: bool,
}

#[derive(Debug)]
struct RingState {
    next_seq: u64,
    events: VecDeque<Event>,
    /// Bytes of output text in `events`.
    output_bytes: usize,
    /// Pieces of output the running request still gets as events of their own.
    separate_left: usize,
    /// While set, the newest event is output that takes more text until then. Readers do not see
    /// it yet, so an event never changes after it was read.
    joining_until: Option<Instant>,
    /// `seq` and request id of the newest output event that was evicted.
    lost_output: Option<(u64, Value)>,
}

impl RingState {
    /// `seq` of the newest event readers may see.
    fn published(&self) -> u64 {
        self.next_seq - 1 - u64::from(self.joining_until.is_some())
    }

    fn close_due(&mut self, now: Instant) {
        if self.joining_until.is_some_and(|until| now >= until) {
            self.joining_until = None;
        }
    }

    /// Add `text` to the newest event, if that still takes text of `request_id`.
    fn join(&mut self, request_id: &Value, text: &str) -> bool {
        if self.joining_until.is_none() {
            return false;
        }
        let Some(event) = self.events.back_mut() else {
            return false;
        };
        match event.data.get_mut("text") {
            Some(Value::String(joined))
                if event.request_id == *request_id
                    && joined.len() + text.len() <= MAX_JOINED_BYTES =>
            {
                joined.push_str(text);
            }
            _ => return false,
        }
        self.output_bytes += text.len();
        self.evict_output_over(MAX_OUTPUT_BYTES);
        true
    }

    fn append(&mut self, capacity: usize, kind: EventKind, request_id: Value, data: Value) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        if self.events.len() == capacity {
            self.evict_oldest();
        }
        let event = Event {
            seq,
            request_id,
            kind,
            data,
        };
        self.output_bytes += event.output_bytes();
        self.events.push_back(event);
        self.evict_output_over(if kind == EventKind::Cancelled {
            MAX_CANCELLED_OUTPUT_BYTES
        } else {
            MAX_OUTPUT_BYTES
        });
        seq
    }

    fn evict_oldest(&mut self) {
        if let Some(event) = self.events.pop_front() {
            self.output_bytes -= event.output_bytes();
            if event.kind == EventKind::Output {
                self.lost_output = Some((event.seq, event.request_id));
            }
        }
    }

    /// Evict the oldest events until at most `limit` bytes of output are left; the newest event
    /// always stays.
    fn evict_output_over(&mut self, limit: usize) {
        while self.output_bytes > limit && self.events.len() > 1 {
            self.evict_oldest();
        }
    }
}

/// Thread-safe bounded event ring with blocking reads.
#[derive(Debug)]
pub struct EventRing {
    capacity: usize,
    state: Mutex<RingState>,
    ready: Condvar,
}

impl EventRing {
    /// A ring retaining at most `capacity` (at least 1) events.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            state: Mutex::new(RingState {
                next_seq: 1,
                events: VecDeque::with_capacity(capacity.min(4096)),
                output_bytes: 0,
                separate_left: SEPARATE_OUTPUTS,
                joining_until: None,
                lost_output: None,
            }),
            ready: Condvar::new(),
        }
    }

    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    fn lock(&self) -> MutexGuard<'_, RingState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Append an event, evicting the oldest when full; returns its `seq`.
    pub fn push(&self, kind: EventKind, request_id: Value, data: Value) -> u64 {
        let mut state = self.lock();
        state.joining_until = None;
        let seq = state.append(self.capacity, kind, request_id, data);
        drop(state);
        self.ready.notify_all();
        seq
    }

    /// Append printed text as an output event, or join it to what the same request just printed
    /// (see the module documentation).
    pub fn push_output(&self, request_id: Value, text: &str) {
        let mut state = self.lock();
        let now = Instant::now();
        state.close_due(now);
        if state.join(&request_id, text) {
            // Readers already wait for this event to close.
            return;
        }
        let joining = state.separate_left == 0;
        state.separate_left = state.separate_left.saturating_sub(1);
        let data = serde_json::json!({ "text": text });
        state.append(self.capacity, EventKind::Output, request_id, data);
        state.joining_until = joining.then(|| now + JOIN_WINDOW);
        drop(state);
        self.ready.notify_all();
    }

    /// The running request is over: publish the rest of its output, and start the next request
    /// with separate output events again.
    pub fn end_output(&self) {
        let mut state = self.lock();
        state.separate_left = SEPARATE_OUTPUTS;
        if state.joining_until.take().is_some() {
            drop(state);
            self.ready.notify_all();
        }
    }

    /// The `seq` of the newest event (0 when none were ever pushed). That event takes no more
    /// text from here on, so a reader that starts after it misses nothing.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        let mut state = self.lock();
        state.joining_until = None;
        state.published()
    }

    /// Advance the sequence counter after restoring a checkpoint in a respawned WASM worker so
    /// subsequent events continue strictly after `last_seq`.
    pub fn restore_last_seq(&self, last_seq: u64) {
        let mut state = self.lock();
        if last_seq + 1 > state.next_seq {
            state.next_seq = last_seq + 1;
        }
    }

    /// Up to `max` events with `seq > after`.
    #[must_use]
    pub fn since(&self, after: u64, max: usize) -> EventBatch {
        let mut state = self.lock();
        state.close_due(Instant::now());
        Self::collect(&state, after, max)
    }

    /// Like [`Self::since`], but waits up to `timeout` for at least one new event.
    #[must_use]
    pub fn wait_since(&self, after: u64, max: usize, timeout: Duration) -> EventBatch {
        Self::collect(&self.wait(after, timeout), after, max)
    }

    /// Wait up to `timeout` for an event with `seq > after`; returns the `seq` of the newest
    /// event readers may see.
    #[must_use]
    pub fn wait_newer(&self, after: u64, timeout: Duration) -> u64 {
        self.wait(after, timeout).published()
    }

    fn wait(&self, after: u64, timeout: Duration) -> MutexGuard<'_, RingState> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            let now = Instant::now();
            state.close_due(now);
            if state.published() > after || now >= deadline {
                return state;
            }
            // A joined output event closes on time even when nothing more is printed.
            let wake = state
                .joining_until
                .map_or(deadline, |until| until.min(deadline));
            state = self
                .ready
                .wait_timeout(state, wake - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    fn collect(state: &RingState, after: u64, max: usize) -> EventBatch {
        let oldest_seq = state.events.front().map_or(0, |event| event.seq);
        let dropped = oldest_seq > after.saturating_add(1);
        let missing = state
            .lost_output
            .as_ref()
            .filter(|(seq, _)| *seq > after)
            .map(|(seq, request_id)| Event {
                seq: *seq,
                request_id: request_id.clone(),
                kind: EventKind::Output,
                data: serde_json::json!({ "text": MISSING_OUTPUT }),
            });
        let published = state.published();
        // `seq` only grows along the ring. A reader that keeps up, like the browser after every
        // line, has nearly all of it already.
        let new = state.events.partition_point(|event| event.seq <= after);
        let retained = state
            .events
            .range(new..)
            .take_while(|event| event.seq <= published)
            .cloned();
        let events: Vec<Event> = missing
            .into_iter()
            .chain(retained)
            .take(max.max(1))
            .collect();
        let next_after = events.last().map_or_else(
            || after.min(published).max(oldest_seq.saturating_sub(1)),
            |event| event.seq,
        );
        EventBatch {
            events,
            next_after,
            oldest_seq,
            dropped,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The output text of `batch`, joined.
    fn text_of(batch: &EventBatch) -> String {
        batch
            .events
            .iter()
            .filter(|event| event.kind == EventKind::Output)
            .map(|event| event.data["text"].as_str().unwrap())
            .collect()
    }

    /// Wherever a reader stands, it gets the events behind that point that it may see, also where
    /// restoring a checkpoint has left a gap in the numbers.
    #[test]
    fn every_cursor_gets_what_is_behind_it() {
        for joining in [false, true] {
            let ring = EventRing::new(8);
            for step in 0..13 {
                if step == 9 {
                    ring.restore_last_seq(20);
                }
                ring.push(EventKind::StateChanged, Value::Null, Value::Null);
            }
            let kept = [6, 7, 8, 9, 21, 22, 23, 24];
            let mut state = ring.lock();
            // As if the newest one still took more text.
            state.joining_until = joining.then(|| Instant::now() + Duration::from_secs(3600));
            for after in 0..30 {
                for max in [0, 1, 3, 100] {
                    let batch = EventRing::collect(&state, after, max);
                    let seen = |&seq: &u64| seq > after && !(joining && seq == 24);
                    let expected: Vec<u64> =
                        (kept.into_iter().filter(seen)).take(max.max(1)).collect();
                    let found: Vec<u64> = batch.events.iter().map(|event| event.seq).collect();
                    assert_eq!(found, expected, "after {after}, at most {max}");
                }
            }
        }
    }

    #[test]
    fn sequences_start_at_one_and_increase() {
        let ring = EventRing::new(4);
        assert_eq!(ring.last_seq(), 0);
        let a = ring.push(
            EventKind::Output,
            Value::from(1),
            serde_json::json!({"text": "a"}),
        );
        let b = ring.push(EventKind::Error, Value::from(1), serde_json::json!({}));
        assert_eq!((a, b), (1, 2));
        let batch = ring.since(0, 10);
        assert_eq!(batch.events.len(), 2);
        assert_eq!(batch.next_after, 2);
        assert!(!batch.dropped);
        assert!(ring.since(2, 10).events.is_empty());
        assert_eq!(ring.since(2, 10).next_after, 2);
    }

    #[test]
    fn evicts_oldest_and_reports_drops() {
        let ring = EventRing::new(3);
        for _ in 0..5 {
            ring.push(EventKind::StateChanged, Value::Null, Value::Null);
        }
        let batch = ring.since(0, 10);
        assert_eq!(
            batch.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
        assert_eq!(batch.oldest_seq, 3);
        assert!(batch.dropped);
        assert!(!ring.since(2, 10).dropped);
        assert_eq!(ring.since(0, 2).next_after, 4);
    }

    #[test]
    fn a_reader_that_missed_output_is_told_once_where() {
        let ring = EventRing::new(3);
        for text in ["a\n", "b\n", "c\n"] {
            ring.push_output(Value::from("r1"), text);
        }
        ring.push(EventKind::StateChanged, Value::from("r1"), Value::Null);
        ring.push_output(Value::from("r2"), "d\n");
        ring.push(EventKind::StateChanged, Value::from("r2"), Value::Null);
        // Output 1 to 3 is gone; the notice takes the place of the newest of them.
        let batch = ring.since(0, 10);
        let seen: Vec<_> = batch.events.iter().map(|e| (e.seq, e.kind)).collect();
        assert_eq!(
            seen,
            [
                (3, EventKind::Output),
                (4, EventKind::StateChanged),
                (5, EventKind::Output),
                (6, EventKind::StateChanged),
            ]
        );
        assert_eq!(batch.events[0].request_id, "r1");
        assert_eq!(text_of(&batch), format!("{MISSING_OUTPUT}d\n"));
        assert!(batch.dropped);
        let mut after = 0;
        for want in 3..=6 {
            let batch = ring.since(after, 1);
            assert_eq!(batch.events[0].seq, want);
            after = batch.next_after;
        }
        assert!(ring.since(after, 1).events.is_empty());
        // A reader that has seen the last lost output misses a state change only.
        ring.push(EventKind::StateChanged, Value::Null, Value::Null);
        let batch = ring.since(3, 10);
        assert!(batch.dropped);
        assert_eq!(text_of(&batch), "d\n");
    }

    #[test]
    fn a_flood_of_output_is_joined_without_losing_order_or_text() {
        let ring = EventRing::new(1024);
        let id = Value::from("r1");
        let mut want = String::new();
        for i in 0..50_000 {
            let line = format!("line {i}\n");
            ring.push_output(id.clone(), &line);
            want.push_str(&line);
        }
        ring.push(EventKind::Error, id.clone(), Value::Null);
        ring.push_output(id.clone(), "after the error\n");
        ring.push_output(Value::from("r2"), "of another request\n");
        want.push_str("after the error\nof another request\n");
        ring.end_output();
        let batch = ring.since(0, usize::MAX);
        assert!(!batch.dropped);
        assert_eq!(text_of(&batch), want);
        assert!(
            batch
                .events
                .iter()
                .all(|event| event.output_bytes() <= MAX_JOINED_BYTES)
        );
        let tail: Vec<_> = batch.events[batch.events.len() - 3..]
            .iter()
            .map(|event| (event.kind, event.request_id.clone()))
            .collect();
        assert_eq!(
            tail,
            [
                (EventKind::Error, id.clone()),
                (EventKind::Output, id),
                (EventKind::Output, Value::from("r2")),
            ]
        );
    }

    #[test]
    fn short_output_keeps_one_event_per_piece() {
        let ring = EventRing::new(1024);
        for _request in 0..3 {
            let before = ring.last_seq();
            for _ in 0..SEPARATE_OUTPUTS {
                ring.push_output(Value::Null, "x\n");
            }
            assert_eq!(ring.last_seq() - before, SEPARATE_OUTPUTS as u64);
            ring.end_output();
        }
    }

    /// A ring whose request has used up its separate events.
    fn joining_ring() -> EventRing {
        let ring = EventRing::new(1024);
        for _ in 0..SEPARATE_OUTPUTS {
            ring.push_output(Value::Null, "x");
        }
        ring
    }

    #[test]
    fn an_event_never_changes_after_a_reader_could_see_it() {
        let ring = joining_ring();
        let last = ring.last_seq();
        ring.push_output(Value::Null, "a");
        // `last_seq` is where a new reader starts, so what follows must be a new event.
        let start = ring.last_seq();
        assert_eq!(start, last + 1);
        ring.push_output(Value::Null, "b");
        ring.push_output(Value::Null, "c");
        // Nothing more is printed: the text still arrives (in one event or, on a slow machine, two).
        let (mut after, mut text) = (start, String::new());
        while text.len() < 2 {
            let batch = ring.wait_since(after, 8, Duration::from_secs(60));
            assert!(!batch.events.is_empty(), "only {text:?} arrived");
            text.push_str(&text_of(&batch));
            after = batch.next_after;
        }
        assert_eq!(text, "bc");
        ring.push_output(Value::Null, "d");
        ring.end_output();
        assert_eq!(text_of(&ring.since(last, 8)), "abcd");
        assert_eq!(
            ring.wait_newer(last, Duration::ZERO),
            ring.last_seq(),
            "everything is published"
        );
    }

    #[test]
    fn kept_output_is_bounded_in_bytes_and_shorter_after_a_cancel() {
        let ring = joining_ring();
        let block = "y".repeat(MAX_JOINED_BYTES);
        for _ in 0..200 {
            ring.push_output(Value::Null, &block);
        }
        ring.end_output();
        let text = text_of(&ring.since(0, usize::MAX));
        assert_eq!(text.len(), MAX_OUTPUT_BYTES + MISSING_OUTPUT.len());
        ring.push(EventKind::Cancelled, Value::Null, Value::Null);
        let batch = ring.since(0, usize::MAX);
        assert_eq!(
            text_of(&batch).len(),
            MAX_CANCELLED_OUTPUT_BYTES + MISSING_OUTPUT.len()
        );
        assert_eq!(batch.events.last().unwrap().kind, EventKind::Cancelled);
        // One piece of output larger than the whole budget is still delivered.
        let huge = "z".repeat(MAX_OUTPUT_BYTES + 1);
        ring.push_output(Value::Null, &huge);
        assert!(text_of(&ring.since(0, usize::MAX)).ends_with(&huge));
    }

    #[test]
    fn wait_since_returns_when_an_event_arrives() {
        let ring = std::sync::Arc::new(EventRing::new(8));
        let writer = std::sync::Arc::clone(&ring);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            writer.push(EventKind::Output, Value::Null, Value::Null);
        });
        let batch = ring.wait_since(0, 8, Duration::from_secs(5));
        handle.join().unwrap();
        assert_eq!(batch.events.len(), 1);
        let empty = ring.wait_since(1, 8, Duration::from_millis(5));
        assert!(empty.events.is_empty());
    }

    #[test]
    fn notification_envelope_shape() {
        let event = Event {
            seq: 9,
            request_id: Value::from("r1"),
            kind: EventKind::PlotAdded,
            data: serde_json::json!({}),
        };
        let note = event.to_notification();
        assert_eq!(note["method"], "event");
        assert_eq!(note["params"]["kind"], "plot_added");
        assert_eq!(note["params"]["protocol_version"], PROTOCOL_VERSION);
        assert!(note.get("id").is_none());
    }
}
