//! Files a setting names that may lie on a server that is off. The system waits about 20 s for such a server, so the
//! first question runs on a thread of its own and is waited for briefly; the setting's default is used meanwhile.

/// How long the start may wait for one path.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
    use std::time::{Duration, Instant};

    use super::WAIT;

    /// How often a silent path is asked again.
    const RETRY: Duration = Duration::from_secs(30);

    /// Paths asked before: `true` once the file was seen, `false` while its server is silent.
    static ASKED: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());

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
            if ok {
                asked.insert(key, true);
            }
        });
        if thread.is_err() {
            // Nothing was asked, so nothing is known: stay on the default, and leave the path to a later question.
            return false;
        }
        if told.recv_timeout(wait).is_ok() {
            return true;
        }
        let mut asked = asked();
        let answered = told.try_recv().is_ok();
        if !answered {
            asked.insert(path.to_owned(), false);
        }
        answered
    }

    /// Whether `path` was found silent and has not answered since. Asks nothing. A path whose probe could not start is
    /// not recorded, so it reads as not silent and is asked again by the next caller.
    pub(crate) fn is_silent(path: &str) -> bool {
        asked().get(path) == Some(&false)
    }

    #[test]
    fn a_silent_path_is_waited_for_once_and_noticed_when_it_answers() {
        let path = "//silent-path-test/working.icc";
        let (answer, server) = mpsc::channel();
        let server = Mutex::new(server);
        let found = move || server.lock().unwrap().recv().is_ok_and(|ok| ok);
        assert!(!answers_within(path, Duration::from_millis(20), Duration::ZERO, found), "given up");
        assert!(is_silent(path));
        // Asking again neither waits nor starts another question.
        assert!(!answers_within(path, Duration::MAX, Duration::ZERO, || false));
        // The system reports the server as gone; the next question finds the file.
        answer.send(false).unwrap();
        answer.send(true).unwrap();
        while is_silent(path) {
            std::thread::yield_now();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{answers, is_silent};

/// The web build has no servers to wait for.
#[cfg(target_arch = "wasm32")]
pub(crate) fn answers(_: &str) -> bool {
    true
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn is_silent(_: &str) -> bool {
    false
}
