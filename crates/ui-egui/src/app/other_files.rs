//! Which other open documents live in a file that was just written (#6597), asked without holding the window on a file
//! that does not answer (#32920). A document that has not answered when its save stops waiting is held: it reads
//! as unsaved and has no file to save to until the answer comes, so neither a close nor a Save relies on a file that may have
//! been written over.

use std::sync::mpsc::{Receiver, Sender, channel};

use super::DocId;

/// How long a save waits to hear about the other open documents before it holds the ones that have not answered.
#[cfg(not(target_arch = "wasm32"))]
const WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// How soon a check that got no thread is tried again.
#[cfg(not(target_arch = "wasm32"))]
const RETRY: std::time::Duration = std::time::Duration::from_millis(250);

/// How soon a file that could not be read is asked about again, in seconds.
const ASK_AGAIN: f64 = 5.0;

/// A document whose file is not yet known to be, or not to be, one of those written.
struct Waiting {
    doc: DocId,
    own: String,
    /// The files written that `own` has still to be compared with.
    written: Vec<Written>,
    held: bool,
}

struct Written {
    path: String,
    /// The file `path` named when it was written, as the thread is to find it: a link or a mapped drive letter may point
    /// elsewhere by the time it looks. The same `path` written to another file is another entry.
    target: String,
    /// The write it was last written by (see [`OtherFiles::written`]): a comparison started before that does not clear it.
    write: u64,
    /// The first write of it since its document waits: a comparison started after that and finding the same file proves the
    /// document's file was written over, whatever came after.
    first: u64,
    /// One of the two files could not be read the last time: when to ask again, in the time of [`egui::InputState::time`].
    unread: Option<f64>,
}

impl Waiting {
    /// Whether an answer is to be expected shortly: not once a file could not be read, which may last.
    fn awaited(&self) -> bool {
        self.written.iter().all(|w| w.unread.is_none())
    }
}

/// A comparison a thread is on.
struct Check {
    own: String,
    path: String,
    target: String,
    /// The writes made when it started: that the files are another one holds for those of `path` up to this one, not for a later
    /// write, after which the file or its names may be other than the thread read them. That they are the same holds for a
    /// document written over by any write of `path` up to this one, also when `path` was written again since.
    write: u64,
}

/// What became of the start of a check.
enum Started {
    #[cfg(not(target_arch = "wasm32"))]
    OnThread,
    #[cfg(not(target_arch = "wasm32"))]
    NoThread,
    #[cfg(target_arch = "wasm32")]
    Answered(Option<bool>),
}

/// What became of a waiting document.
pub(crate) struct Answered {
    pub(crate) doc: DocId,
    pub(crate) held: bool,
    /// The written file that is the document's own; `None` when none of them is.
    pub(crate) written_over: Option<String>,
}

pub(crate) struct OtherFiles {
    /// Whether two files are the same, `None` when they could not be read: not the same as a file that is another one.
    pub(crate) same_file: fn(&str, &str) -> Option<bool>,
    waiting: Vec<Waiting>,
    /// How many files have been written, to tell a comparison from a write that came after it.
    writes: u64,
    /// At most one for each `own`: a file that never answers keeps one thread however often is saved, and takes none
    /// from the files that do answer.
    running: Vec<Check>,
    sender: Sender<(String, Option<bool>)>,
    answers: Receiver<(String, Option<bool>)>,
    answered: Vec<Answered>,
    /// What [`PhotocraftApp::wait_for_held`](crate::PhotocraftApp::wait_for_held) last put in the status bar.
    pub(crate) said: String,
}

impl Default for OtherFiles {
    fn default() -> Self {
        let (sender, answers) = channel();
        Self {
            same_file: |own, path| photocraft_engine::file_cmds::same_file_checked(own, path),
            waiting: Vec::new(),
            writes: 0,
            running: Vec::new(),
            sender,
            answers,
            answered: Vec::new(),
            said: String::new(),
        }
    }
}

/// The file `path` names, with links followed, as it was just written: `path` itself where that cannot be told (the web has no
/// links). Looked at where the file has just been written, which is a file that answers.
fn written_file(path: &str) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(resolved) = std::fs::canonicalize(path) {
        return resolved.to_string_lossy().into_owned();
    }
    path.to_string()
}

impl OtherFiles {
    /// `path` was just written by `saver`: each of `bound` (a document and its file), and each document still waiting from
    /// an earlier save but `saver`, is to be compared with it, with the file that `path` names now, not the one it names when
    /// the thread looks.
    pub(crate) fn written(&mut self, path: &str, saver: DocId, bound: Vec<(DocId, String)>) {
        self.writes += 1;
        let target = written_file(path);
        let bound = bound.into_iter().filter(|(doc, _)| !self.waiting.iter().any(|w| w.doc == *doc)).collect::<Vec<_>>();
        self.waiting.extend(bound.into_iter().map(|(doc, own)| Waiting { doc, own, written: Vec::new(), held: false }));
        for waiting in self.waiting.iter_mut().filter(|w| w.doc != saver) {
            match waiting.written.iter_mut().find(|w| w.path == path && w.target == target) {
                Some(written) => {
                    written.write = self.writes;
                    // Asked about again at once.
                    written.unread = written.unread.map(|_| 0.0);
                }
                None => waiting.written.push(Written { path: path.to_string(), target: target.clone(), write: self.writes, first: self.writes, unread: None }),
            }
        }
    }

    /// The answers that are in, after waiting a short while for those about `path`, but not for a file that could not be read.
    pub(crate) fn wait(&mut self, path: &str, ctx: &egui::Context) -> Vec<Answered> {
        self.ask(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let until = std::time::Instant::now() + WAIT;
            while self.waiting.iter().any(|w| w.awaited() && w.written.iter().any(|w| w.path == path)) {
                let Ok((own, same)) = self.answers.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) else { break };
                self.answer(&own, same, ctx);
                self.ask(ctx);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = path;
        self.poll(ctx)
    }

    /// The answers that are in, without waiting.
    pub(crate) fn poll(&mut self, ctx: &egui::Context) -> Vec<Answered> {
        while let Ok((own, same)) = self.answers.try_recv() {
            self.answer(&own, same, ctx);
        }
        self.ask(ctx);
        std::mem::take(&mut self.answered)
    }

    /// Starts a check for each file that has none under way.
    fn ask(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let mut i = 0;
        while let Some(waiting) = self.waiting.get(i) {
            // A file written under the document's own spelling needs no look at the disk.
            if waiting.written.iter().any(|w| w.path == waiting.own) {
                let own = waiting.own.clone();
                self.settle(i, Some(own));
                continue;
            }
            let busy = self.running.iter().any(|c| c.own == waiting.own);
            let due = waiting.written.iter().filter(|w| w.unread.is_none_or(|again| again <= now));
            // One not asked about yet first, then the one that has waited longest.
            let asked = |w: &Written| w.unread.unwrap_or(f64::MIN);
            let next = due.min_by(|a, b| asked(a).total_cmp(&asked(b))).map(|w| (w.path.clone(), w.target.clone()));
            let Some((path, target)) = next.filter(|_| !busy) else {
                if let Some(again) = waiting.written.iter().filter_map(|w| w.unread).reduce(f64::min).filter(|_| !busy) {
                    // Renewed each time: a frame drawn for something else uses up the last request.
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64((again - now).max(0.0) + 0.05));
                }
                i += 1;
                continue;
            };
            let own = waiting.own.clone();
            self.running.push(Check { own: own.clone(), path, target: target.clone(), write: self.writes });
            match self.start(own.clone(), target, ctx) {
                #[cfg(not(target_arch = "wasm32"))]
                Started::OnThread => i += 1,
                // Answered at once, which may have settled earlier entries.
                #[cfg(target_arch = "wasm32")]
                Started::Answered(same) => {
                    self.answer(&own, same, ctx);
                    i = 0;
                }
                #[cfg(not(target_arch = "wasm32"))]
                Started::NoThread => {
                    self.running.pop();
                    ctx.request_repaint_after(RETRY);
                    i += 1;
                }
            }
        }
    }

    /// Asks on a thread of its own: on a network share that is off, Windows takes about 21 s to answer. With no thread to
    /// be had it is not asked here instead, which could hold the window just as long.
    #[cfg(not(target_arch = "wasm32"))]
    fn start(&self, own: String, target: String, ctx: &egui::Context) -> Started {
        let (same_file, sender, ctx) = (self.same_file, self.sender.clone(), ctx.clone());
        let thread = std::thread::Builder::new().name("same-file-check".into()).spawn(move || {
            let same = same_file(&own, &target);
            if sender.send((own, same)).is_ok() {
                ctx.request_repaint();
            }
        });
        if thread.is_ok() { Started::OnThread } else { Started::NoThread }
    }

    /// The web build has no threads and no network shares: the answer is read here.
    #[cfg(target_arch = "wasm32")]
    fn start(&self, own: String, target: String, _ctx: &egui::Context) -> Started {
        let _ = &self.sender;
        Started::Answered((self.same_file)(&own, &target))
    }

    /// `same` is what the thread found out about `own` and the file it compared it with. A file that could not be read says
    /// neither, so its document goes on waiting and is asked about again later. A waiting document that came, or whose file
    /// was written again, after the thread started has to be compared afresh when the answer is that they are another file:
    /// that is for [`Self::ask`] to start. That they are the same file settles a document written over before the thread
    /// started, also if the file was written again since.
    fn answer(&mut self, own: &str, same: Option<bool>, ctx: &egui::Context) {
        let Some(at) = self.running.iter().position(|c| c.own == own) else { return };
        let Check { path, target, write, .. } = self.running.swap_remove(at);
        let mut i = 0;
        while let Some(waiting) = self.waiting.get_mut(i) {
            // The same file stands for an earlier write too, which a later write of the name does not undo; another file
            // says nothing about a write that came after the thread looked.
            let at = waiting.written.iter().position(|w| w.path == path && w.target == target && if same == Some(true) { w.first } else { w.write } <= write);
            let Some(at) = at.filter(|_| waiting.own == own) else {
                i += 1;
                continue;
            };
            match same {
                Some(true) => self.settle(i, Some(path.clone())),
                Some(false) => {
                    waiting.written.remove(at);
                    if waiting.written.is_empty() {
                        self.settle(i, None);
                    } else {
                        i += 1;
                    }
                }
                None => {
                    waiting.written[at].unread = Some(ctx.input(|i| i.time) + ASK_AGAIN);
                    i += 1;
                }
            }
        }
    }

    fn settle(&mut self, at: usize, written_over: Option<String>) {
        let Waiting { doc, held, .. } = self.waiting.remove(at);
        self.answered.push(Answered { doc, held, written_over });
    }

    /// Holds each document that is still waiting and not yet held; `hold` returns `None` when there is no such document.
    pub(crate) fn hold(&mut self, mut hold: impl FnMut(DocId) -> Option<()>) {
        for waiting in self.waiting.iter_mut().filter(|w| !w.held) {
            waiting.held = hold(waiting.doc).is_some();
        }
    }

    /// Drops the waiting documents `keep` refuses: closed, or given a file again. A check under way goes on counting
    /// until its thread answers.
    pub(crate) fn retain(&mut self, keep: impl Fn(DocId) -> bool) {
        self.waiting.retain(|w| keep(w.doc));
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.waiting.is_empty() && self.running.is_empty()
    }

    pub(crate) fn holds(&self, doc: DocId) -> bool {
        self.waiting.iter().any(|w| w.doc == doc)
    }

    /// Whether an answer about `doc` is to be expected shortly: not while its file cannot be read, which may last.
    pub(crate) fn awaits(&self, doc: DocId) -> bool {
        self.waiting.iter().any(|w| w.doc == doc && w.awaited())
    }

    /// One of the documents [`Self::awaits`] is true of.
    pub(crate) fn any_awaited(&self) -> Option<DocId> {
        self.waiting.iter().find(|w| w.awaited()).map(|w| w.doc)
    }
}
