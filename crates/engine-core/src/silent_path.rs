//! Files a setting names that may lie on a server that is off. The system waits about 20 s for such a server, so the
//! first question runs on a thread of its own and is waited for briefly; the setting's default is used meanwhile. A
//! command that writes a result from such a file waits for it instead ([`wait_for`]).

/// How long the start may wait for one path.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Held by a setting that names a silent path: the path is asked again only while someone holds this.
pub(crate) type Hold = std::sync::Arc<()>;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
    use std::time::{Duration, Instant};

    use super::{Hold, WAIT};

    /// How often a silent path is asked again.
    const RETRY: Duration = Duration::from_secs(30);

    #[derive(Clone, Copy)]
    enum State {
        /// The first question runs since then; callers wait for it together.
        Asking { since: Instant },
        /// The file was seen.
        Answered,
        /// Its server is silent. `probing`: a thread still asks.
        Silent { probing: bool },
    }

    struct Asked {
        state: State,
        /// What the settings naming the path hold.
        hold: Weak<()>,
    }

    impl Asked {
        fn hold(&mut self) -> Hold {
            self.hold.upgrade().unwrap_or_else(|| {
                let hold = Arc::new(());
                self.hold = Arc::downgrade(&hold);
                hold
            })
        }
    }

    static ASKED: Mutex<BTreeMap<String, Asked>> = Mutex::new(BTreeMap::new());

    /// Signalled when a first question ends.
    static TOLD: Condvar = Condvar::new();

    /// See [`revision`].
    static REVISION: AtomicU64 = AtomicU64::new(0);

    fn asked() -> MutexGuard<'static, BTreeMap<String, Asked>> {
        ASKED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump() {
        REVISION.fetch_add(1, Ordering::SeqCst);
    }

    /// Whether `path` can be read without a long wait, also when the answer is that there is no such file. Waits at
    /// most [`WAIT`], and not at all for a path already found silent; then the caller is also given the [`Hold`] that
    /// keeps the path being asked.
    pub(crate) fn answers(path: &str) -> (bool, Option<Hold>) {
        let file = path.to_owned();
        answers_within(path, WAIT, RETRY, move || std::fs::metadata(&file).is_ok())
    }

    fn answers_within(path: &str, wait: Duration, retry: Duration, found: impl Fn() -> bool + Send + 'static) -> (bool, Option<Hold>) {
        let mut asked = asked();
        match asked.get(path).map(|entry| entry.state) {
            // Started under the lock, so two first callers ask once.
            None => {
                if probe(path, wait, retry, found).is_err() {
                    // Nothing was asked, so nothing is known: stay on the default, and leave the path to a later question.
                    bump();
                    return (false, None);
                }
                asked.insert(path.to_owned(), Asked { state: State::Asking { since: Instant::now() }, hold: Weak::new() });
            }
            // Its retries ended when no setting named it: ask again, without waiting.
            Some(State::Silent { probing: false }) => {
                let probing = probe(path, wait, retry, found).is_ok();
                if let Some(entry) = asked.get_mut(path) {
                    entry.state = State::Silent { probing };
                }
            }
            Some(_) => {}
        }
        // Held while waiting, so the retries don't end under a waiting caller.
        let Some(hold) = asked.get_mut(path).map(Asked::hold) else { return (true, None) };
        loop {
            // No entry: the question ended in time, saying there is no such file.
            let Some(entry) = asked.get_mut(path) else { return (true, None) };
            match entry.state {
                State::Answered => return (true, None),
                State::Silent { .. } => return (false, Some(hold)),
                State::Asking { since } => match wait.checked_sub(since.elapsed()).filter(|left| !left.is_zero()) {
                    Some(left) => asked = TOLD.wait_timeout(asked, left).unwrap_or_else(PoisonError::into_inner).0,
                    None => {
                        entry.state = State::Silent { probing: true };
                        bump();
                        TOLD.notify_all();
                    }
                },
            }
        }
    }

    /// Asks for `path` on a thread of its own, and, past `wait`, again every `retry` while the path is held.
    fn probe(path: &str, wait: Duration, retry: Duration, found: impl Fn() -> bool + Send + 'static) -> std::io::Result<()> {
        let key = path.to_owned();
        let thread = std::thread::Builder::new().name("pc-path-probe".into()).spawn(move || {
            let start = Instant::now();
            loop {
                let ok = found();
                {
                    let mut asked = asked();
                    let Some(entry) = asked.get_mut(&key) else { return };
                    if ok {
                        answered(entry);
                        return;
                    }
                    match entry.state {
                        State::Answered => return,
                        State::Asking { .. } if start.elapsed() < wait => {
                            asked.remove(&key);
                            TOLD.notify_all();
                            return;
                        }
                        State::Asking { .. } => {
                            entry.state = State::Silent { probing: true };
                            bump();
                            TOLD.notify_all();
                        }
                        State::Silent { .. } => {}
                    }
                }
                std::thread::sleep(retry);
                let mut asked = asked();
                let Some(entry) = asked.get_mut(&key) else { return };
                match entry.state {
                    State::Answered => return,
                    _ if entry.hold.strong_count() == 0 => {
                        entry.state = State::Silent { probing: false };
                        // A default cached for this path is not found again, so its next use asks anew.
                        bump();
                        return;
                    }
                    _ => {}
                }
            }
        });
        thread.map(drop)
    }

    /// Records that the file of `entry` was seen.
    fn answered(entry: &mut Asked) {
        if matches!(entry.state, State::Silent { .. }) {
            bump();
        }
        entry.state = State::Answered;
        TOLD.notify_all();
    }

    /// Waits for `path` as long as the system does, unless its file was seen before. For a command that writes a result
    /// from the file: the default that stands in for a slow one must not end up in it.
    pub(crate) fn wait_for(path: &str) {
        if asked().get(path).is_some_and(|entry| matches!(entry.state, State::Answered)) {
            return;
        }
        if std::fs::metadata(path).is_ok() {
            answered(asked().entry(path.to_owned()).or_insert(Asked { state: State::Answered, hold: Weak::new() }));
        }
    }

    /// Changes when a path is given up on, when a silent one answers, when its retries end and when a question could
    /// not be asked. Read it before resolving a file and cache the result under it: a default that stood in for the
    /// file is then never found again once the file might resolve. Asks nothing.
    pub(crate) fn revision() -> u64 {
        REVISION.load(Ordering::SeqCst)
    }

    #[test]
    fn a_silent_path_is_waited_for_once_and_noticed_when_it_answers() {
        let path = "//silent-path-test/working.icc";
        let (answer, server) = std::sync::mpsc::channel();
        let server = Mutex::new(server);
        let found = move || server.lock().unwrap().recv().is_ok_and(|ok| ok);
        let unasked = revision();
        let (answered, hold) = answers_within(path, Duration::from_millis(20), Duration::ZERO, found);
        assert!(!answered, "given up");
        let silent = revision();
        assert_ne!(silent, unasked, "a default cached before the question is not found again");
        // Asking again neither waits nor starts another question.
        assert!(!answers_within(path, Duration::MAX, Duration::ZERO, || false).0);
        // The system reports the server as gone; the next question finds the file.
        answer.send(false).unwrap();
        answer.send(true).unwrap();
        while !answers_within(path, Duration::MAX, Duration::ZERO, || false).0 {
            std::thread::yield_now();
        }
        assert_ne!(revision(), silent, "a default cached while silent is not found again");
        drop(hold);
    }

    #[test]
    fn a_path_no_setting_holds_is_left_alone_until_it_is_asked_for_again() {
        let path = "//silent-path-test/released.icc";
        // A rendezvous: each answer is taken by one question.
        let (answer, server) = std::sync::mpsc::sync_channel(0);
        let server = Mutex::new(server);
        let found = move || server.lock().unwrap().recv().is_ok_and(|ok| ok);
        let (answered, hold) = answers_within(path, Duration::from_millis(20), Duration::ZERO, found);
        assert!(!answered);
        drop(hold);
        assert!((0..3).any(|_| answer.send(false).is_err()), "nobody asks on");
        // Named again: asked anew.
        let (_, _hold) = answers_within(path, Duration::MAX, Duration::ZERO, || true);
        while !answers_within(path, Duration::MAX, Duration::ZERO, || false).0 {
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_second_first_caller_shares_the_question() {
        let path = "//silent-path-test/shared.icc";
        let (started, asking) = std::sync::mpsc::channel();
        let (answer, server) = std::sync::mpsc::channel::<()>();
        let server = Mutex::new(server);
        let first = std::thread::spawn(move || {
            answers_within(path, Duration::MAX, Duration::ZERO, move || {
                let _ = started.send(());
                server.lock().unwrap().recv().is_ok()
            })
            .0
        });
        asking.recv().unwrap();
        let (answered, _hold) = answers_within(path, Duration::from_millis(20), Duration::ZERO, || panic!("asked twice"));
        assert!(!answered);
        assert!(!first.join().unwrap(), "a path given up on is not waited for");
        answer.send(()).unwrap();
    }

    #[test]
    fn waiting_for_a_given_up_file_finds_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("slow.icc");
        std::fs::write(&file, b"profile").unwrap();
        let path = file.to_str().unwrap();
        let (_answer, server) = std::sync::mpsc::channel::<()>();
        let server = Mutex::new(server);
        let (answered, _hold) = answers_within(path, Duration::from_millis(20), Duration::ZERO, move || server.lock().unwrap().recv().is_ok());
        assert!(!answered);
        wait_for(path);
        assert!(answers(path).0);
    }

    #[test]
    fn a_silent_working_cmyk_file_is_not_opened() {
        use craft_cms::Builtin;

        use crate::color_cmds::ColorExt;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("working.icc");
        std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
        let path = file.to_str().unwrap();
        let (_answer, server) = std::sync::mpsc::channel::<()>();
        let server = Mutex::new(server);
        let (answered, _hold) = answers_within(path, Duration::from_millis(20), Duration::ZERO, move || server.lock().unwrap().recv().is_ok());
        assert!(!answered);
        let mut s = crate::session();
        s.color_mut().settings.working_cmyk = path.to_owned();
        assert_eq!(s.color().working_cmyk_converter().profile().description, Builtin::CoatedCmyk.profile().description);
        assert!(s.color().read_working_cmyk().is_none(), "nothing is read or kept");
        wait_for(path);
        assert_eq!(s.color().working_cmyk_converter().profile().description, Builtin::CoatedFogra39.profile().description);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{answers, revision, wait_for};

/// The web build has no servers to wait for.
#[cfg(target_arch = "wasm32")]
pub(crate) fn answers(_: &str) -> (bool, Option<Hold>) {
    (true, None)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn wait_for(_: &str) {}

#[cfg(target_arch = "wasm32")]
pub(crate) fn revision() -> u64 {
    0
}
