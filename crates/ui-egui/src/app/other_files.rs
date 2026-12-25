//! Which other open documents live in a file that was just written (#6597), asked without holding the window on a file
//! that does not answer (#32920). A document that has not answered when its save stops waiting is held: it has no file and
//! reads as unsaved until the answer comes, so neither a close nor a Save relies on a file that may have been written over.

use std::sync::mpsc::{Receiver, Sender, channel};

use super::DocId;

/// How long a save waits to hear about the other open documents before it holds the ones that have not answered.
#[cfg(not(target_arch = "wasm32"))]
const WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// How soon a check that got no thread is tried again.
#[cfg(not(target_arch = "wasm32"))]
const RETRY: std::time::Duration = std::time::Duration::from_millis(250);

/// A document whose file is not yet known to be, or not to be, one of those written.
struct Waiting {
    doc: DocId,
    own: String,
    /// The files written that `own` has still to be compared with.
    written: Vec<String>,
    held: bool,
}

/// A comparison a thread is on.
struct Check {
    own: String,
    path: String,
}

/// What became of the start of a check.
enum Started {
    #[cfg(not(target_arch = "wasm32"))]
    OnThread,
    #[cfg(not(target_arch = "wasm32"))]
    NoThread,
    #[cfg(target_arch = "wasm32")]
    Answered(bool),
}

/// What became of a waiting document.
pub(crate) struct Answered {
    pub(crate) doc: DocId,
    pub(crate) own: String,
    pub(crate) held: bool,
    /// The written file that is the document's own; `None` when none of them is.
    pub(crate) written_over: Option<String>,
}

pub(crate) struct OtherFiles {
    pub(crate) same_file: fn(&str, &str) -> bool,
    waiting: Vec<Waiting>,
    /// At most one for each `own`: a file that never answers keeps one thread however often is saved, and takes none
    /// from the files that do answer.
    running: Vec<Check>,
    sender: Sender<(String, bool)>,
    answers: Receiver<(String, bool)>,
    answered: Vec<Answered>,
}

impl Default for OtherFiles {
    fn default() -> Self {
        let (sender, answers) = channel();
        Self {
            same_file: |own, path| photocraft_engine::file_cmds::same_file(own, path),
            waiting: Vec::new(),
            running: Vec::new(),
            sender,
            answers,
            answered: Vec::new(),
        }
    }
}

impl OtherFiles {
    /// `path` was just written by `saver`: each of `bound` (a document and its file), and each document still waiting from
    /// an earlier save but `saver`, is to be compared with it.
    pub(crate) fn written(&mut self, path: &str, saver: DocId, bound: Vec<(DocId, String)>) {
        self.waiting.extend(bound.into_iter().map(|(doc, own)| Waiting { doc, own, written: Vec::new(), held: false }));
        for waiting in self.waiting.iter_mut().filter(|w| w.doc != saver) {
            if !waiting.written.iter().any(|p| p == path) {
                waiting.written.push(path.to_string());
            }
        }
    }

    /// The answers that are in, after waiting a short while for those about `path`.
    pub(crate) fn wait(&mut self, path: &str, ctx: &egui::Context) -> Vec<Answered> {
        self.ask(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let until = std::time::Instant::now() + WAIT;
            while self.waiting.iter().any(|w| w.written.iter().any(|p| p == path)) {
                let Ok((own, same)) = self.answers.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) else { break };
                self.answer(&own, same);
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
            self.answer(&own, same);
        }
        self.ask(ctx);
        std::mem::take(&mut self.answered)
    }

    /// Starts a check for each file that has none under way.
    fn ask(&mut self, ctx: &egui::Context) {
        let mut i = 0;
        while let Some(waiting) = self.waiting.get(i) {
            // A file written under the document's own spelling needs no look at the disk.
            if waiting.written.contains(&waiting.own) {
                let own = waiting.own.clone();
                self.settle(i, Some(own));
                continue;
            }
            let busy = self.running.iter().any(|c| c.own == waiting.own);
            let Some(path) = waiting.written.first().filter(|_| !busy).cloned() else {
                i += 1;
                continue;
            };
            let own = waiting.own.clone();
            self.running.push(Check { own: own.clone(), path: path.clone() });
            match self.start(own.clone(), path, ctx) {
                #[cfg(not(target_arch = "wasm32"))]
                Started::OnThread => i += 1,
                // Answered at once, which may have settled earlier entries.
                #[cfg(target_arch = "wasm32")]
                Started::Answered(same) => {
                    self.answer(&own, same);
                    i = 0;
                }
                #[cfg(not(target_arch = "wasm32"))]
                Started::NoThread => {
                    self.running.pop();
                    ctx.request_repaint_after(RETRY);
                    return;
                }
            }
        }
    }

    /// Asks on a thread of its own: on a network share that is off, Windows takes about 21 s to answer. With no thread to
    /// be had it is not asked here instead, which could hold the window just as long.
    #[cfg(not(target_arch = "wasm32"))]
    fn start(&self, own: String, path: String, ctx: &egui::Context) -> Started {
        let (same_file, sender, ctx) = (self.same_file, self.sender.clone(), ctx.clone());
        let thread = std::thread::Builder::new().name("same-file-check".into()).spawn(move || {
            let same = same_file(&own, &path);
            if sender.send((own, same)).is_ok() {
                ctx.request_repaint();
            }
        });
        if thread.is_ok() { Started::OnThread } else { Started::NoThread }
    }

    /// The web build has no threads and no network shares: the answer is read here.
    #[cfg(target_arch = "wasm32")]
    fn start(&self, own: String, path: String, _ctx: &egui::Context) -> Started {
        let _ = &self.sender;
        Started::Answered((self.same_file)(&own, &path))
    }

    fn answer(&mut self, own: &str, same: bool) {
        let Some(at) = self.running.iter().position(|c| c.own == own) else { return };
        let path = self.running.swap_remove(at).path;
        let mut i = 0;
        while let Some(waiting) = self.waiting.get_mut(i) {
            if waiting.own != own || !waiting.written.contains(&path) {
                i += 1;
            } else if same {
                self.settle(i, Some(path.clone()));
            } else {
                waiting.written.retain(|p| *p != path);
                if waiting.written.is_empty() {
                    self.settle(i, None);
                } else {
                    i += 1;
                }
            }
        }
    }

    fn settle(&mut self, at: usize, written_over: Option<String>) {
        let Waiting { doc, own, held, .. } = self.waiting.remove(at);
        self.answered.push(Answered { doc, own, held, written_over });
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

    pub(crate) fn forget(&mut self, doc: DocId) {
        self.waiting.retain(|w| w.doc != doc);
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.waiting.is_empty() && self.running.is_empty()
    }

    pub(crate) fn holds(&self, doc: DocId) -> bool {
        self.waiting.iter().any(|w| w.doc == doc)
    }

    pub(crate) fn holds_any(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// The file a held document had.
    pub(crate) fn held_file(&self, doc: DocId) -> Option<&str> {
        self.waiting.iter().find(|w| w.doc == doc).map(|w| w.own.as_str())
    }
}
