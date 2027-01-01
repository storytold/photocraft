//! Whether a file being opened could be a camera raw, found out away from the UI thread.
//!
//! RAW Develop's filmstrip waits for the opens that may still queue a raw (`camera_raw_ui::files_still_opening`),
//! so a raw that finishes later still gets its tile. The import identifies a raw by its contents, never by its
//! filename, so the guess reads the file the same way (`photocraft_io::raw::is_raw`): the first bytes settle every
//! format but TIFF, whose raws (DNG, NEF, ARW, …) differ from a plain TIFF only in their tags, so a TIFF is read
//! whole. A file still queued behind the job limit is read for its first bytes only: its TIFF is read whole once its
//! open has a job, so the queue holds no file in memory beside the open-job limit. A TIFF is read whole only once
//! the filmstrip asks for the answer ([`RawGuess::ask`]: a raw waits on RAW Develop's shelf), so opening a plain TIFF
//! with no raw waiting reads nothing beside the open itself. The reads run on two worker
//! threads, one for first bytes and one for whole TIFFs: a slow or unavailable disk stalls the guess, never the
//! window, and at most one TIFF is in memory at a time. A guess whose open has ended (every holder dropped it) is
//! skipped, and a TIFF's read stops between chunks, so a queued guess of an open that is gone costs the others
//! nothing. A read already blocked in the system call (a stalled network mount) can't be interrupted, and the
//! guesses behind it wait for it. Until a worker has answered, the file counts as a possible raw.

#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// The worker has not answered yet.
const PENDING: u8 = 0;
/// The file is, or may be, a raw: it was read as one, or could not be read to tell.
const MAYBE_RAW: u8 = 1;
/// The file's contents are not a raw's.
const NOT_RAW: u8 = 2;
/// A TIFF that may be a raw, whose whole read waits for its open to start (it is queued behind the job limit) and
/// for the filmstrip to ask for the answer. Counts as a possible raw, like [`MAYBE_RAW`].
const DEFERRED: u8 = 3;

/// How many bytes of a file's start settle every raw format that isn't a TIFF.
#[cfg(not(target_arch = "wasm32"))]
const HEAD_LEN: usize = 16;

/// The largest TIFF read whole to tell a raw from a plain TIFF. A larger one is not read: it counts as a possible raw
/// only when its extension is a raw format's (a large DNG or 3FR still opens as a raw), so a large plain TIFF
/// does not hold RAW Develop's filmstrip for as long as the file takes to open.
#[cfg(not(target_arch = "wasm32"))]
const MAX_TIFF_READ: u64 = 512 << 20;

/// What is known about whether an open may queue a raw. Clones share the answer.
#[derive(Clone, Debug)]
pub struct RawGuess(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    state: AtomicU8,
    /// Whether a TIFF may be read whole now. A file queued behind the job limit has not been given a job slot yet,
    /// so it reads no more than its first bytes: a TIFF waits as [`DEFERRED`] until its open starts.
    whole_tiff: AtomicBool,
    /// Whether the answer is wanted: nothing waits on a raw yet until the filmstrip asks ([`RawGuess::ask`]), so a
    /// TIFF is not read whole before that.
    asked: AtomicBool,
    /// The file the guess is about; empty when there is none.
    #[cfg(not(target_arch = "wasm32"))]
    path: String,
}

impl RawGuess {
    fn with(state: u8, whole_tiff: bool, asked: bool, path: &str) -> Self {
        #[cfg(target_arch = "wasm32")]
        let _ = path;
        Self(Arc::new(Inner {
            state: AtomicU8::new(state),
            whole_tiff: AtomicBool::new(whole_tiff),
            asked: AtomicBool::new(asked),
            #[cfg(not(target_arch = "wasm32"))]
            path: path.to_string(),
        }))
    }

    /// An open that can't queue a raw: its bytes are not one's, or it has none (a smart object, a PSD prompt).
    pub fn not_raw() -> Self {
        Self::with(NOT_RAW, true, true, "")
    }

    /// An open that is, or may be, a raw.
    pub fn maybe_raw() -> Self {
        Self::with(MAYBE_RAW, true, true, "")
    }

    /// The guess for the file at `path`, answered later by the worker thread: a TIFF is read whole only once
    /// [`Self::ask`] is called. A path that can't be handed to the worker stays a possible raw.
    pub fn of_path(path: &str) -> Self {
        Self::request(path, true)
    }

    /// The guess for a file queued behind the job limit: only its first bytes are read, so the queue holds no file
    /// in memory outside the open-job limit. A TIFF stays a possible raw until both [`Self::start_whole_read`] (its
    /// open has a job) and [`Self::ask`] have been called for it.
    pub fn of_queued_path(path: &str) -> Self {
        Self::request(path, false)
    }

    fn request(path: &str, whole_tiff: bool) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = worker() {
            let guess = Self::with(PENDING, whole_tiff, false, path);
            if worker.send((path.to_string(), guess.clone())).is_ok() {
                return guess;
            }
        }
        let _ = (path, whole_tiff);
        Self::maybe_raw()
    }

    /// The open of the file has started: a TIFF, whose whole read was held back while it was queued, may be read
    /// once the answer is asked for. Without a worker the file stays a possible raw.
    pub fn start_whole_read(&self) {
        self.0.whole_tiff.store(true, Ordering::SeqCst);
        self.read_whole_tiff_if_due();
    }

    /// Asks whether the open may queue a raw, because one waits for it: a TIFF is read whole now (once its open has
    /// started) to tell. Gives [`Self::may_be_raw`]'s answer.
    pub fn ask(&self) -> bool {
        self.0.asked.store(true, Ordering::SeqCst);
        self.read_whole_tiff_if_due();
        self.may_be_raw()
    }

    /// Sends a TIFF held back as [`DEFERRED`] to the whole-file worker once its open has started and its answer has
    /// been asked for. Each of the three steps that complete those conditions (the worker's head read, the start, the
    /// ask) stores its own fact and then calls this, so the last one sees them all; the swap lets exactly one send it.
    fn read_whole_tiff_if_due(&self) {
        let inner = &self.0;
        if inner.whole_tiff.load(Ordering::SeqCst)
            && inner.asked.load(Ordering::SeqCst)
            && inner.state.compare_exchange(DEFERRED, PENDING, Ordering::SeqCst, Ordering::SeqCst).is_ok()
        {
            self.read_whole_tiff();
        }
    }

    /// Hands the TIFF to the worker that reads whole files.
    fn read_whole_tiff(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if tiff_worker().is_some_and(|queue| queue.send((self.0.path.clone(), self.clone())).is_ok()) {
            return;
        }
        self.set(MAYBE_RAW);
    }

    fn set(&self, state: u8) {
        self.0.state.store(state, Ordering::SeqCst);
    }

    /// Whether the open may still queue a raw: true until the worker has found the file's contents to be another
    /// format's.
    pub fn may_be_raw(&self) -> bool {
        self.0.state.load(Ordering::Acquire) != NOT_RAW
    }

    /// Whether nothing holds this guess but a worker's queue: its open has ended, so nobody will ask for the answer.
    #[cfg(not(target_arch = "wasm32"))]
    fn abandoned(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }

    /// Waits up to `timeout` for the worker's answer; false when it has not come. A TIFF waiting for its open to
    /// start counts as answered.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_settled(&self, timeout: std::time::Duration) -> bool {
        let start = std::time::Instant::now();
        while self.0.state.load(Ordering::Acquire) == PENDING {
            if start.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        true
    }
}

/// One worker thread's queue.
#[cfg(not(target_arch = "wasm32"))]
type Queue = std::sync::mpsc::Sender<(String, RawGuess)>;

/// Starts a worker thread that answers the guesses sent to it; `None` where no thread can be started. A guess nobody
/// holds any more (its open ended, or was cancelled) is skipped, so the worker never reads for an open that is gone.
#[cfg(not(target_arch = "wasm32"))]
fn spawn(name: &str, answer: impl Fn(&str, &RawGuess) + Send + 'static) -> Option<Queue> {
    let (tx, rx) = std::sync::mpsc::channel::<(String, RawGuess)>();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            for (path, guess) in rx {
                if !guess.abandoned() {
                    answer(&path, &guess);
                }
            }
        })
        .ok()
        .map(|_| tx)
}

/// The queue to the worker that reads a file's first bytes, started on first use. It settles every file but a TIFF at
/// once, so a TIFF read whole never holds up the answer for another file.
#[cfg(not(target_arch = "wasm32"))]
fn worker() -> Option<&'static Queue> {
    static WORKER: std::sync::OnceLock<Option<Queue>> = std::sync::OnceLock::new();
    WORKER
        .get_or_init(|| {
            spawn("raw-guess", |path, guess| match classify_head(path) {
                Head::Settled(state) => guess.set(state),
                // A TIFF is read whole by the second worker, once its open has a job and its answer is asked for;
                // without that worker the file stays a possible raw. The open may have started, or the answer been
                // asked for, before the state is stored: the check after it sees that.
                Head::Tiff => {
                    guess.set(DEFERRED);
                    guess.read_whole_tiff_if_due();
                }
            })
        })
        .as_ref()
}

/// The queue to the worker that reads whole TIFFs, started on first use.
#[cfg(not(target_arch = "wasm32"))]
fn tiff_worker() -> Option<&'static Queue> {
    static WORKER: std::sync::OnceLock<Option<Queue>> = std::sync::OnceLock::new();
    WORKER
        .get_or_init(|| {
            spawn("raw-guess-tiff", |path, guess| {
                if let Some(state) = classify_tiff(path, guess) {
                    guess.set(state);
                }
            })
        })
        .as_ref()
}

/// Whether `head` starts a TIFF or BigTIFF, byte order either way.
#[cfg(not(target_arch = "wasm32"))]
fn is_tiff_header(head: &[u8]) -> bool {
    [b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"].iter().any(|magic| head.starts_with(*magic))
}

/// What a file's first bytes say.
#[cfg(not(target_arch = "wasm32"))]
enum Head {
    /// The answer.
    Settled(u8),
    /// A TIFF small enough to read whole (a larger one is settled by its extension).
    Tiff,
}

/// Reads `path`'s first bytes. Only a regular file is opened: reading a pipe or a device could wait forever.
#[cfg(not(target_arch = "wasm32"))]
fn classify_head(path: &str) -> Head {
    let Ok(meta) = std::fs::metadata(path) else { return Head::Settled(MAYBE_RAW) };
    if !meta.is_file() {
        return Head::Settled(MAYBE_RAW);
    }
    let Ok(mut file) = std::fs::File::open(path) else { return Head::Settled(MAYBE_RAW) };
    let mut head = [0u8; HEAD_LEN];
    let mut len = 0;
    while len < HEAD_LEN {
        match file.read(&mut head[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Head::Settled(MAYBE_RAW),
        }
    }
    let head = &head[..len];
    if photocraft_io::raw::is_raw(head) {
        Head::Settled(MAYBE_RAW)
    } else if !is_tiff_header(head) {
        Head::Settled(NOT_RAW)
    } else if meta.len() > MAX_TIFF_READ {
        // Too large to read whole: the filename is all there is to go on, as before the guess read contents.
        Head::Settled(if has_raw_extension(path) { MAYBE_RAW } else { NOT_RAW })
    } else {
        Head::Tiff
    }
}

/// Whether `path`'s extension is one of the camera raw formats' (`photocraft_io::raw::EXTENSIONS`), in any case.
#[cfg(not(target_arch = "wasm32"))]
fn has_raw_extension(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|ext| photocraft_io::raw::EXTENSIONS.contains(&ext.to_string_lossy().to_ascii_lowercase().as_str()))
}

/// The state of the TIFF at `path`, read whole; `None` when its open ended while it was being read.
#[cfg(not(target_arch = "wasm32"))]
fn classify_tiff(path: &str, guess: &RawGuess) -> Option<u8> {
    const CHUNK: u64 = 8 << 20;
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Some(MAYBE_RAW);
    }
    let Ok(file) = std::fs::File::open(path) else { return Some(MAYBE_RAW) };
    let mut file = file.take(MAX_TIFF_READ);
    let mut bytes = Vec::new();
    loop {
        if guess.abandoned() {
            return None;
        }
        match (&mut file).take(CHUNK).read_to_end(&mut bytes) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return Some(MAYBE_RAW),
        }
    }
    Some(if photocraft_io::raw::is_raw(&bytes) { MAYBE_RAW } else { NOT_RAW })
}
