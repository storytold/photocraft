//! A live panel instance: one persistent wasmi instance, its blobs, timers and event queue.
//!
//! A filter gets a fresh instance per band ([`crate::Plugin::apply`]); a panel keeps one for as
//! long as the panel is open, because it holds the plug-in's whole state machine. The host owns
//! everything around it — the queue, the timers, the blobs — so the plug-in still has no imports.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use serde_json::Value;

use crate::blobs::Blobs;
use crate::ops::{self, Operation};
use crate::runtime::{Deadline, Live, Plugin};
use crate::{Error, Kind, Result};

/// Most events queued for one instance before the oldest UI events are dropped.
pub const MAX_QUEUE: usize = 1024;
/// Most timers one instance may have pending.
pub const MAX_TIMERS: usize = 32;
/// Failures inside the rolling [`FAILURE_WINDOW_MS`] window that stop automatic recovery.
pub const MAX_FAILURES: usize = 3;
/// The rolling window those failures are counted in.
pub const FAILURE_WINDOW_MS: u64 = 60_000;

/// The event queue. `doc.changed` and `panel.visible` describe a state, so a newer one replaces the
/// pending one; when the queue is full the oldest `ui.*` event is dropped, and only then the front.
#[derive(Debug, Default, Clone)]
pub struct Queue {
    events: VecDeque<Value>,
}

impl Queue {
    pub fn push(&mut self, event: Value) {
        let kind = event.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        if matches!(kind.as_str(), "doc.changed" | "panel.visible")
            && let Some(slot) = self.events.iter_mut().find(|e| e.get("type").and_then(Value::as_str) == Some(kind.as_str()))
        {
            *slot = event;
            return;
        }
        if self.events.len() >= MAX_QUEUE {
            match self.events.iter().position(|e| e.get("type").and_then(Value::as_str).is_some_and(|t| t.starts_with("ui."))) {
                Some(i) => {
                    self.events.remove(i);
                }
                None => {
                    self.events.pop_front();
                }
            }
        }
        self.events.push_back(event);
    }

    pub fn pop(&mut self) -> Option<Value> {
        self.events.pop_front()
    }
    pub fn len(&self) -> usize {
        self.events.len()
    }
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
    pub fn clear(&mut self) {
        self.events.clear();
    }
    /// The queued event types, oldest first (for `plugin.panel.inspect`).
    pub fn kinds(&self) -> Vec<String> {
        self.events.iter().map(|e| e.get("type").and_then(Value::as_str).unwrap_or_default().to_string()).collect()
    }
}

/// Pending timers, keyed by the id the plug-in chose.
#[derive(Debug, Default, Clone)]
pub struct Timers {
    due: BTreeMap<String, u64>,
}

impl Timers {
    /// Arms `id` for `now + ms`, or moves it if it was already armed.
    pub fn set(&mut self, id: &str, ms: u64, now: u64) -> Result<()> {
        if !self.due.contains_key(id) && self.due.len() >= MAX_TIMERS {
            return Err(Error::Limit(format!("{MAX_TIMERS} timers are already pending")));
        }
        self.due.insert(id.to_string(), now.saturating_add(ms));
        Ok(())
    }
    pub fn clear(&mut self, id: &str) -> bool {
        self.due.remove(id).is_some()
    }
    /// Ids that came due, in id order, removed from the set.
    pub fn take_due(&mut self, now: u64) -> Vec<String> {
        let due: Vec<String> = self.due.iter().filter(|(_, at)| **at <= now).map(|(id, _)| id.clone()).collect();
        for id in &due {
            self.due.remove(id);
        }
        due
    }
    pub fn len(&self) -> usize {
        self.due.len()
    }
    pub fn is_empty(&self) -> bool {
        self.due.is_empty()
    }
    pub fn clear_all(&mut self) {
        self.due.clear();
    }
    /// Milliseconds until the next timer is due, for a host that repaints when one is; `None` when
    /// none is armed. A timer already due gives `0`.
    pub fn next_due_in(&self, now: u64) -> Option<u64> {
        self.due.values().map(|at| at.saturating_sub(now)).min()
    }
}

/// The failure window: three failures inside a rolling minute stop automatic recovery.
///
/// The host owns one of these per panel plug-in, not per instance: it has to survive a restart for
/// a crash-looping plug-in to be recognisable as one. Failures age out at exactly
/// [`FAILURE_WINDOW_MS`], matching the document-command rate window.
#[derive(Debug, Default, Clone)]
pub struct Failures {
    at: VecDeque<u64>,
}

impl Failures {
    /// Drops failures at or outside the trailing window.
    pub fn prune(&mut self, now: u64) {
        while self.at.front().is_some_and(|t| now.saturating_sub(*t) >= FAILURE_WINDOW_MS) {
            self.at.pop_front();
        }
    }
    /// Records a failure and says whether the window is now tripped.
    pub fn record(&mut self, now: u64) -> bool {
        self.prune(now);
        self.at.push_back(now);
        self.tripped_at(now)
    }
    /// Whether at least [`MAX_FAILURES`] failures fall inside the trailing window at `now`.
    pub fn tripped_at(&self, now: u64) -> bool {
        self.at.iter().filter(|at| now.saturating_sub(**at) < FAILURE_WINDOW_MS).count() >= MAX_FAILURES
    }
    pub fn len(&self) -> usize {
        self.at.len()
    }
    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }
    pub fn clear(&mut self) {
        self.at.clear();
    }
}

enum EventTransfer {
    HostRejected(Error),
    Ready(Vec<u8>),
}

/// A running panel plug-in. Dropping it ends the instance and releases its blobs.
pub struct Instance {
    plugin: Arc<Plugin>,
    live: Option<Live>,
    blobs: Blobs,
    queue: Queue,
    timers: Timers,
    stopped: Option<Error>,
}

impl std::fmt::Debug for Instance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Instance")
            .field("plugin", &self.plugin.id())
            .field("stopped", &self.stopped)
            .field("queued", &self.queue.len())
            .field("timers", &self.timers.len())
            .field("blobs", &self.blobs.len())
            .finish()
    }
}

impl Instance {
    /// Instantiates a panel plug-in. Only `kind: "panel"` plug-ins have an instance: a filter is run
    /// per band, never kept.
    pub fn start(plugin: Arc<Plugin>) -> Result<Instance> {
        let deadline = Deadline::after_ms(plugin.limits().panel_wall_time_ms);
        Self::start_with_deadline(plugin, &deadline)
    }

    /// Instantiates a panel within a deadline the host can reuse for its initial events.
    pub fn start_with_deadline(plugin: Arc<Plugin>, deadline: &Deadline) -> Result<Instance> {
        if plugin.manifest().kind != Kind::Panel {
            return Err(Error::Abi(format!("plug-in {:?} is a filter, not a panel", plugin.id())));
        }
        let live = plugin.instantiate(deadline)?;
        deadline.check()?;
        let (max_blob_bytes, max_blob_total_bytes) = (plugin.limits().max_blob_bytes, plugin.limits().max_blob_total_bytes);
        Ok(Instance {
            plugin,
            live: Some(live),
            blobs: Blobs::with_caps(max_blob_bytes, max_blob_total_bytes),
            queue: Queue::default(),
            timers: Timers::default(),
            stopped: None,
        })
    }

    /// Builds a retained stopped panel when instantiation itself failed, so the UI can show the
    /// reason and offer Restart without keeping a Wasmi store alive.
    pub fn stopped(plugin: Arc<Plugin>, error: Error) -> Instance {
        let (max_blob_bytes, max_blob_total_bytes) = (plugin.limits().max_blob_bytes, plugin.limits().max_blob_total_bytes);
        Instance {
            plugin,
            live: None,
            blobs: Blobs::with_caps(max_blob_bytes, max_blob_total_bytes),
            queue: Queue::default(),
            timers: Timers::default(),
            stopped: Some(error),
        }
    }

    pub fn plugin(&self) -> &Plugin {
        &self.plugin
    }

    /// Sends one event and returns the operations the plug-in replied with.
    ///
    /// Any failure — a trap, an exhausted budget, unparsable or invalid operations — stops the
    /// instance. The caller decides what to do next: nothing here touches the document, and the
    /// failure window ([`Failures`]) belongs to the caller, since it has to outlive a restart.
    pub fn send(&mut self, event: &Value) -> Result<Vec<Operation>> {
        let deadline = Deadline::after_ms(self.plugin.limits().panel_wall_time_ms);
        self.send_with_deadline(event, &deadline)
    }

    /// Sends an event using the host call's existing deadline.
    pub fn send_with_deadline(&mut self, event: &Value, deadline: &Deadline) -> Result<Vec<Operation>> {
        if let Some(error) = &self.stopped {
            return Err(error.clone());
        }
        let transfer = self.prepare_event(event)?;
        match transfer {
            EventTransfer::HostRejected(error) => Err(error),
            EventTransfer::Ready(bytes) => {
                let result = self.send_inner(&bytes, deadline);
                if let Err(error) = result {
                    self.stop(error.clone());
                    return Err(error);
                }
                result
            }
        }
    }

    /// Sends an event whose JSON serialization and byte limit the host has already checked. Only
    /// failures from the Wasmi instance or its reply stop this instance; a host-side event refusal
    /// leaves it running so the caller can distinguish host work from plug-in failure.
    pub fn send_prepared(&mut self, bytes: &[u8], deadline: &Deadline) -> Result<Vec<Operation>> {
        if let Some(error) = &self.stopped {
            return Err(error.clone());
        }
        if bytes.len() > ops::MAX_EVENT_BYTES {
            return Err(Error::Limit(format!("event is {} bytes (limit {})", bytes.len(), ops::MAX_EVENT_BYTES)));
        }
        if self.live.is_none() {
            let error = Error::Failed("the panel instance is unavailable".into());
            self.stop(error.clone());
            return Err(error);
        }
        let result = self.send_inner(bytes, deadline);
        if let Err(error) = result {
            self.stop(error.clone());
            return Err(error);
        }
        result
    }

    fn prepare_event(&self, event: &Value) -> Result<EventTransfer> {
        let bytes = match serde_json::to_vec(event) {
            Ok(bytes) => bytes,
            Err(error) => return Ok(EventTransfer::HostRejected(Error::Ops(format!("could not serialize an event: {error}")))),
        };
        if bytes.len() > ops::MAX_EVENT_BYTES {
            return Ok(EventTransfer::HostRejected(Error::Limit(format!("event is {} bytes (limit {})", bytes.len(), ops::MAX_EVENT_BYTES))));
        }
        Ok(EventTransfer::Ready(bytes))
    }

    fn send_inner(&mut self, bytes: &[u8], deadline: &Deadline) -> Result<Vec<Operation>> {
        deadline.check()?;
        let Some(live) = self.live.as_mut() else {
            return Err(Error::Failed("the panel instance is unavailable".into()));
        };
        let reply = self.plugin.send_event(live, bytes, deadline)?;
        let operations = ops::parse(&reply)?;
        deadline.check()?;
        Ok(operations)
    }

    /// Stops the instance and drops everything it held, including the Wasmi store and linear memory.
    /// The first stopping reason is kept; later calls do not replace it.
    pub fn stop(&mut self, error: Error) {
        self.stopped.get_or_insert(error);
        self.live = None;
        self.queue.clear();
        self.timers.clear_all();
        self.blobs.clear();
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.is_some()
    }
    pub fn stopped_reason(&self) -> Option<&Error> {
        self.stopped.as_ref()
    }

    pub fn blobs(&self) -> &Blobs {
        &self.blobs
    }
    pub fn blobs_mut(&mut self) -> &mut Blobs {
        &mut self.blobs
    }
    pub fn queue(&self) -> &Queue {
        &self.queue
    }
    pub fn queue_mut(&mut self) -> &mut Queue {
        &mut self.queue
    }
    pub fn timers(&self) -> &Timers {
        &self.timers
    }
    pub fn timers_mut(&mut self) -> &mut Timers {
        &mut self.timers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn state_events_coalesce_and_ui_events_do_not() {
        let mut q = Queue::default();
        q.push(json!({"type": "doc.changed", "revision": 1}));
        q.push(json!({"type": "doc.changed", "revision": 2}));
        q.push(json!({"type": "panel.visible", "visible": true}));
        q.push(json!({"type": "panel.visible", "visible": false}));
        q.push(json!({"type": "ui.click", "id": "a"}));
        q.push(json!({"type": "ui.click", "id": "b"}));
        assert_eq!(q.len(), 4);
        assert_eq!(q.kinds(), ["doc.changed", "panel.visible", "ui.click", "ui.click"]);
        assert_eq!(q.pop().unwrap()["revision"], 2, "the newest doc.changed replaced the pending one");
        assert_eq!(q.pop().unwrap()["visible"], false);
    }

    #[test]
    fn a_full_queue_drops_the_oldest_ui_event_first() {
        let mut q = Queue::default();
        q.push(json!({"type": "doc.changed", "revision": 1}));
        for i in 0..MAX_QUEUE - 1 {
            q.push(json!({"type": "ui.change", "id": i}));
        }
        assert_eq!(q.len(), MAX_QUEUE);
        // One more: the oldest ui.change goes, not the doc.changed behind it.
        q.push(json!({"type": "ui.change", "id": "last"}));
        assert_eq!(q.len(), MAX_QUEUE);
        assert_eq!(q.kinds()[0], "doc.changed");
        assert_eq!(q.pop().unwrap()["revision"], 1);
        assert_eq!(q.pop().unwrap()["id"], 1);
    }

    #[test]
    fn timers_are_capped_rearmed_and_taken_in_order() {
        let mut t = Timers::default();
        t.set("a", 100, 1_000).unwrap();
        t.set("b", 50, 1_000).unwrap();
        assert_eq!(t.take_due(1_040), Vec::<String>::new());
        assert_eq!(t.take_due(1_050), ["b"]);
        assert_eq!(t.take_due(2_000), ["a"]);
        assert!(t.is_empty(), "a fired timer is gone");

        // Re-arming is not a new timer, so the cap is not reached.
        t.set("a", 10, 0).unwrap();
        t.set("a", 20, 0).unwrap();
        assert_eq!(t.len(), 1);
        for i in 0..MAX_TIMERS - 1 {
            t.set(&format!("t{i}"), 10, 0).unwrap();
        }
        assert_eq!(t.len(), MAX_TIMERS);
        assert!(matches!(t.set("one-too-many", 10, 0), Err(Error::Limit(_))));
        assert!(t.clear("t0"));
        assert!(!t.clear("t0"));

        // What a host that repaints when a timer is due asks: the nearest one, and none when idle.
        let mut t = Timers::default();
        assert_eq!(t.next_due_in(0), None);
        t.set("soon", 50, 1_000).unwrap();
        t.set("late", 500, 1_000).unwrap();
        assert_eq!(t.next_due_in(1_000), Some(50));
        assert_eq!(t.next_due_in(1_040), Some(10));
        assert_eq!(t.next_due_in(1_050), Some(0), "a due timer is not a negative wait");
        assert_eq!(t.next_due_in(9_999), Some(0));
    }

    #[test]
    fn three_failures_in_a_minute_trip_the_window() {
        let mut f = Failures::default();
        assert!(!f.record(0));
        assert!(!f.record(1_000));
        assert!(f.record(2_000));
        assert!(f.tripped_at(59_999));
        assert!(!f.tripped_at(FAILURE_WINDOW_MS), "an age of exactly 60 seconds leaves the window");
        // Failures older than the window fall out of it, so an old crash spree does not count
        // against a plug-in that has since been fine.
        let mut g = Failures::default();
        g.record(0);
        g.record(1);
        assert!(!g.record(FAILURE_WINDOW_MS + 1), "the first two are outside the window");
        assert_eq!(g.len(), 1, "both old failures aged out");
    }
}
