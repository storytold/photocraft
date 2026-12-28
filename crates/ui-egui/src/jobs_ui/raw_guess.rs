//! Whether a file being opened could be a camera raw, found out away from the UI thread.
//!
//! RAW Develop's filmstrip waits for the opens that may still queue a raw (`camera_raw_ui::files_still_opening`),
//! so a raw that finishes later still gets its tile. The import identifies a raw by its contents, never by its
//! filename, so the guess reads the file the same way (`photocraft_io::raw::is_raw`): the first bytes settle every
//! format but TIFF, whose raws (DNG, NEF, ARW, …) differ from a plain TIFF only in their tags, so a TIFF is read
//! whole. The reads run on one worker thread: a slow or unavailable disk stalls the guess, never the window, and
//! at most one file is in memory at a time. Until the worker has answered, the file counts as a possible raw.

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

/// The largest TIFF read whole to tell a raw from a plain TIFF. A larger one counts as a possible raw: the answer
/// only matters for opens running beside a raw, and a wrong "not a raw" costs a photograph its filmstrip tile.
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

/// The queue to the worker thread, started on first use; `None` where no thread can be started.
#[cfg(not(target_arch = "wasm32"))]
fn worker() -> Option<&'static std::sync::mpsc::Sender<(String, RawGuess)>> {
    static WORKER: std::sync::OnceLock<Option<std::sync::mpsc::Sender<(String, RawGuess)>>> = std::sync::OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<(String, RawGuess)>();
            std::thread::Builder::new()
                .name("raw-guess".into())
                .spawn(move || {
                    for (path, guess) in rx {
                        guess.0.store(classify(&path), Ordering::Release);
                    }
                })
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

/// Whether `head` starts a TIFF or BigTIFF, byte order either way.
#[cfg(not(target_arch = "wasm32"))]
fn is_tiff_header(head: &[u8]) -> bool {
    [b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"].iter().any(|magic| head.starts_with(*magic))
}

/// The state for the file at `path`. Only a regular file is opened: reading a pipe or a device could wait forever.
#[cfg(not(target_arch = "wasm32"))]
fn classify(path: &str) -> u8 {
    let Ok(meta) = std::fs::metadata(path) else { return MAYBE_RAW };
    if !meta.is_file() {
        return MAYBE_RAW;
    }
    let Ok(mut file) = std::fs::File::open(path) else { return MAYBE_RAW };
    let mut head = [0u8; HEAD_LEN];
    let mut len = 0;
    while len < HEAD_LEN {
        match file.read(&mut head[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return MAYBE_RAW,
        }
    }
    let head = &head[..len];
    if photocraft_io::raw::is_raw(head) {
        return MAYBE_RAW;
    }
    if !is_tiff_header(head) {
        return NOT_RAW;
    }
    if meta.len() > MAX_TIFF_READ {
        return MAYBE_RAW;
    }
    let mut bytes = head.to_vec();
    match file.take(MAX_TIFF_READ).read_to_end(&mut bytes) {
        Ok(_) if photocraft_io::raw::is_raw(&bytes) => MAYBE_RAW,
        Ok(_) => NOT_RAW,
        Err(_) => MAYBE_RAW,
    }
}
