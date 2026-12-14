//! The Fontconfig family lookups behind [`crate::fonts::FontDb::substitute_family`].
//!
//! `fc-match` is a process: about 20 ms each, 0.3 s when Fontconfig's cache is cold. The shared
//! engine of the desktop app asks for it on one worker thread, so a layout never waits for it: the
//! layout draws with the bundled fallback until the answer comes, and the app is woken to redraw
//! the text that asked. Any other database (a document's own engine, the CLI, a test) asks
//! in line, so its output doesn't depend on timing.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};

/// The family whose answer tells a real alias from Fontconfig's default.
pub(crate) const DEFAULT: &str = "sans-serif";

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// What the desktop app wants run when an answer arrives ([`watch`]).
static WAKE: OnceLock<Wake> = OnceLock::new();
/// Moves with each answer a worker delivers.
static ANSWERS: AtomicU64 = AtomicU64::new(0);

/// Has the shared engine ask `fc-match` off-thread, and runs `wake` (on the worker) when an
/// answer arrives. Only the first call counts.
pub(crate) fn watch(wake: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Arc::new(wake));
}

/// Changes whenever a worker delivered an answer.
pub(crate) fn answers() -> u64 {
    ANSWERS.load(Ordering::Relaxed)
}

#[derive(Default)]
struct State {
    /// Moves when the cache is cleared, so an answer asked before it is dropped.
    epoch: u64,
    /// The answers layouts see.
    answers: HashMap<String, Option<String>>,
    /// Answers a worker delivered that layouts don't see yet ([`Cache::apply`]).
    ready: HashMap<String, Option<String>>,
    /// The names asked of the worker.
    asked: HashSet<String>,
}

/// `fc-match` answers by family name.
pub(crate) struct Cache {
    state: Arc<Mutex<State>>,
    lookup: fn(&str) -> Option<String>,
    /// Set: asked on a worker thread, which runs this after each answer.
    wake: Option<Wake>,
    tx: Option<mpsc::Sender<(u64, String)>>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Cache {
    pub(crate) fn new(lookup: fn(&str) -> Option<String>) -> Self {
        Self { state: Arc::default(), lookup, wake: None, tx: None }
    }

    /// Asks off-thread from now on, as [`watch`] set up for the app (without it, in line).
    pub(crate) fn go_background(&mut self) {
        if let Some(wake) = WAKE.get() {
            self.go_background_with(wake.clone());
        }
    }

    /// Asks off-thread from now on, running `wake` after each answer (unless already background).
    pub(crate) fn go_background_with(&mut self, wake: Wake) {
        if self.wake.is_none() {
            self.wake = Some(wake);
        }
    }

    /// Forgets every answer (a font install can change them) and those still asked.
    pub(crate) fn clear(&mut self) {
        let mut state = lock(&self.state);
        state.epoch += 1;
        state.answers.clear();
        state.ready.clear();
        state.asked.clear();
    }

    /// The family Fontconfig gives `name`. `None` when it has none, and when a background lookup
    /// hasn't answered yet (it is started here).
    pub(crate) fn answer(&mut self, name: &str) -> Option<String> {
        let mut state = lock(&self.state);
        if let Some(answer) = state.answers.get(name) {
            return answer.clone();
        }
        if self.wake.is_none() {
            drop(state);
            let answer = (self.lookup)(name);
            lock(&self.state).answers.insert(name.to_string(), answer.clone());
            return answer;
        }
        // The default first, as the name's answer means nothing without it.
        let epoch = state.epoch;
        let wanted: Vec<&str> = [DEFAULT, name].into_iter().filter(|n| state.asked.insert((*n).to_string())).collect();
        drop(state);
        for n in wanted {
            self.send(epoch, n);
        }
        None
    }

    fn send(&mut self, epoch: u64, name: &str) {
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel();
            let (state, lookup, wake) = (self.state.clone(), self.lookup, self.wake.clone());
            if std::thread::Builder::new().name("photocraft-fc-match".into()).spawn(move || work(&rx, &state, lookup, wake.as_ref())).is_err() {
                return;
            }
            self.tx = Some(tx);
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send((epoch, name.to_string()));
        }
    }

    /// The names with an answer waiting that layouts don't see yet, so the text that asked can
    /// be found and redrawn ([`Self::apply`] then shows the answers).
    pub(crate) fn ready(&self) -> Vec<String> {
        let mut names: Vec<String> = lock(&self.state).ready.iter().filter(|(n, a)| n.as_str() != DEFAULT && a.is_some()).map(|(n, _)| n.clone()).collect();
        names.sort();
        names
    }

    /// Shows layouts the answers that arrived.
    pub(crate) fn apply(&mut self) {
        let mut state = lock(&self.state);
        let ready = std::mem::take(&mut state.ready);
        state.answers.extend(ready);
    }
}

/// The worker: answers the names it is sent, in order, until its [`Cache`] is dropped.
fn work(rx: &mpsc::Receiver<(u64, String)>, state: &Mutex<State>, lookup: fn(&str) -> Option<String>, wake: Option<&Wake>) {
    for (epoch, name) in rx {
        let answer = lookup(&name);
        let mut state = lock(state);
        if state.epoch != epoch {
            continue;
        }
        let report = name != DEFAULT && answer.is_some();
        state.ready.insert(name, answer);
        drop(state);
        if report {
            ANSWERS.fetch_add(1, Ordering::Relaxed);
            if let Some(wake) = wake {
                wake();
            }
        }
    }
}
