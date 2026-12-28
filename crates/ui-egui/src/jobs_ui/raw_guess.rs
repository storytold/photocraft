//! Whether a file being opened could be a camera raw, found out away from the UI thread.
//!
//! RAW Develop's filmstrip waits for the opens that may still queue a raw (`camera_raw_ui::files_still_opening`),
//! so a raw that finishes later still gets its tile. The import identifies a raw by its contents, never by its
//! filename, so the guess reads the file the same way (`photocraft_io::raw::is_raw`): the first bytes settle every
//! format but TIFF, whose raws (DNG, NEF, ARW, …) differ from a plain TIFF only in their tags, so a TIFF is read
//! whole. The reads run on two worker threads, one for first bytes and one for whole TIFFs: a slow or unavailable
//! disk stalls the guess, never the window, and at most one TIFF is in memory at a time. A guess whose open has
//! ended (every holder dropped it) is skipped, and a TIFF's read stops between chunks, so an open that is gone
//! costs the others nothing more. Until a worker has answered, the file counts as a possible raw.

#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// The worker has not answered yet.
#[cfg(not(target_arch = "wasm32"))]
const PENDING: u8 = 0;
/// The file is, or may be, a raw: it was read as one, or could not be read to tell.
const MAYBE_RAW: u8 = 1;
/// The file's contents are not a raw's.
const NOT_RAW: u8 = 2;

/// How many bytes of a file's start settle every raw format that isn't a TIFF.
#[cfg(not(target_arch = "wasm32"))]
const HEAD_LEN: usize = 16;

/// The largest TIFF read whole to tell a raw from a plain TIFF. A larger one is not a raw: no camera writes such a
/// raw, and counting it as one would hold RAW Develop's filmstrip for as long as the file takes to open.
#[cfg(not(target_arch = "wasm32"))]
const MAX_TIFF_READ: u64 = 512 << 20;

/// What is known about whether an open may queue a raw. Clones share the answer.
#[derive(Clone, Debug)]
pub struct RawGuess(Arc<AtomicU8>);

impl RawGuess {
    fn with(state: u8) -> Self {
        Self(Arc::new(AtomicU8::new(state)))
    }

    /// An open that can't queue a raw: its bytes are not one's, or it has none (a smart object, a PSD prompt).
    pub fn not_raw() -> Self {
        Self::with(NOT_RAW)
    }

    /// An open that is, or may be, a raw.
    pub fn maybe_raw() -> Self {
        Self::with(MAYBE_RAW)
    }

    /// The guess for the file at `path`, answered later by the worker thread. A path that can't be handed to the
    /// worker stays a possible raw.
    pub fn of_path(path: &str) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = worker() {
            let guess = Self::with(PENDING);
            if worker.send((path.to_string(), guess.clone())).is_ok() {
                return guess;
            }
        }
        let _ = path;
        Self::maybe_raw()
    }

    /// Whether the open may still queue a raw: true until the worker has found the file's contents to be another
    /// format's.
    pub fn may_be_raw(&self) -> bool {
        self.0.load(Ordering::Acquire) != NOT_RAW
    }

    /// Whether nothing holds this guess but a worker's queue: its open has ended, so nobody will ask for the answer.
    #[cfg(not(target_arch = "wasm32"))]
    fn abandoned(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }

    /// Waits up to `timeout` for the worker's answer; false when it has not come.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_settled(&self, timeout: std::time::Duration) -> bool {
        let start = std::time::Instant::now();
        while self.0.load(Ordering::Acquire) == PENDING {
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
                Head::Settled(state) => guess.0.store(state, Ordering::Release),
                // A TIFF is read whole by the second worker; without it the file stays a possible raw.
                Head::Tiff => {
                    if tiff_worker().is_none_or(|queue| queue.send((path.to_string(), guess.clone())).is_err()) {
                        guess.0.store(MAYBE_RAW, Ordering::Release);
                    }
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
                    guess.0.store(state, Ordering::Release);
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
    /// A TIFF small enough to read whole.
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
    } else if !is_tiff_header(head) || meta.len() > MAX_TIFF_READ {
        Head::Settled(NOT_RAW)
    } else {
        Head::Tiff
    }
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
