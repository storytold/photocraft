//! Files a setting names that may lie on a server that is off. The system waits about 20 s for such a server, so the
//! first question runs on a thread of its own and is waited for briefly; the setting's default is used meanwhile.

/// How long the start may wait for one path.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
    use std::time::{Duration, Instant};

    use super::WAIT;

    /// How often a silent path is asked again.
    const RETRY: Duration = Duration::from_secs(30);

    /// Paths asked before: `true` once the file was seen, `false` while its server is silent.
    static ASKED: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());

    /// See [`revision`].
    static REVISION: AtomicU64 = AtomicU64::new(0);

    fn asked() -> MutexGuard<'static, BTreeMap<String, bool>> {
        ASKED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `path` can be read without a long wait, also when the answer is that there is no such file. Waits at
    /// most [`WAIT`], and not at all for a path already found silent.
    pub(crate) fn answers(path: &str) -> bool {
        let file = path.to_owned();
        answers_within(path, WAIT, RETRY, move || std::fs::metadata(&file).is_ok())
    }

    fn answers_within(path: &str, wait: Duration, retry: Duration, found: impl Fn() -> bool + Send + 'static) -> bool {
        if let Some(&answered) = asked().get(path) {
            return answered;
        }
        let (tell, told) = mpsc::channel();
        let key = path.to_owned();
        let thread = std::thread::Builder::new().name("pc-path-probe".into()).spawn(move || {
            let start = Instant::now();
            let mut ok = found();
            // Past the limit nobody waits: ask on until the file is there.
            while !ok && start.elapsed() >= wait {
                std::thread::sleep(retry);
                ok = found();
            }
            // Told under the lock, so a caller giving up at this moment sees it.
            let mut asked = asked();
            let _ = tell.send(());
            if ok && asked.insert(key, true) == Some(false) {
                REVISION.fetch_add(1, Ordering::SeqCst);
            }
        });
        if thread.is_err() {
            // Nothing was asked, so nothing is known: stay on the default, and leave the path to a later question.
            REVISION.fetch_add(1, Ordering::SeqCst);
            return false;
        }
        if told.recv_timeout(wait).is_ok() {
            return true;
        }
        let mut asked = asked();
        let answered = told.try_recv().is_ok();
        if !answered {
            asked.insert(path.to_owned(), false);
            REVISION.fetch_add(1, Ordering::SeqCst);
        }
        answered
    }

    /// Changes when a path is given up on, when a silent one answers and when a question could not be asked. Read it
    /// before resolving a file and cache the result under it: a default that stood in for the file is then never found
    /// again once the file might resolve. Asks nothing.
    pub(crate) fn revision() -> u64 {
        REVISION.load(Ordering::SeqCst)
    }

    #[test]
    fn a_silent_path_is_waited_for_once_and_noticed_when_it_answers() {
        let path = "//silent-path-test/working.icc";
        let (answer, server) = mpsc::channel();
        let server = Mutex::new(server);
        let found = move || server.lock().unwrap().recv().is_ok_and(|ok| ok);
        let unasked = revision();
        assert!(!answers_within(path, Duration::from_millis(20), Duration::ZERO, found), "given up");
        let silent = revision();
        assert_ne!(silent, unasked, "a default cached before the question is not found again");
        // Asking again neither waits nor starts another question.
        assert!(!answers_within(path, Duration::MAX, Duration::ZERO, || false));
        // The system reports the server as gone; the next question finds the file.
        answer.send(false).unwrap();
        answer.send(true).unwrap();
        while !answers_within(path, Duration::MAX, Duration::ZERO, || false) {
            std::thread::yield_now();
        }
        assert_ne!(revision(), silent, "a default cached while silent is not found again");
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{answers, revision};

/// The web build has no servers to wait for.
#[cfg(target_arch = "wasm32")]
pub(crate) fn answers(_: &str) -> bool {
    true
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn revision() -> u64 {
    0
}
