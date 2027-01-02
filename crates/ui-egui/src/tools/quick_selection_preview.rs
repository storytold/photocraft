//! Quick Selection's live selection (#36144): while a stroke is dragged, the canvas shows the outline of the selection the
//! release will commit, growing with the drag.
//!
//! The selection is the command's own (`smartselect_cmds::QuickStroke`) for the stroke so far, worked out on a worker thread.
//! The next one starts when the last one is done, with every point the stroke has by then, so a large picture shows the
//! outline later but never slows the drag. The web build has no worker threads: there the drag shows its trail as before.

use std::sync::Arc;

use photocraft_doc::DocId;
use photocraft_engine::smartselect_cmds::QuickStroke;
use photocraft_raster::Surface;

use crate::PhotocraftApp;
use crate::canvas::paint_tool::PaintStroke;
use crate::state::Tool;

/// What the canvas shows of the stroke.
pub(crate) struct Shown {
    /// The selection the stroke leaves, `None` for none.
    pub(crate) selection: Option<Surface>,
    /// The size of its document.
    pub(crate) size: [u32; 2],
}

/// One stroke's preview.
pub(crate) struct Preview {
    doc: DocId,
    revision: u64,
    /// The stroke the running worker, or the last one, has.
    asked: QuickStroke,
    job: Option<std::sync::mpsc::Receiver<Shown>>,
    shown: Option<Shown>,
}

/// Brings the preview of `stroke` up to the worker's answer and asks for the next one when the stroke has gone on. Returns
/// whether the canvas shows the selection, so that no trail is needed.
pub(crate) fn feed(app: &mut PhotocraftApp, stroke: &PaintStroke) -> bool {
    let Some((doc, revision, quick)) = asked_now(app, stroke) else {
        clear(app);
        return false;
    };
    // Another document or state (an undo during the drag): what was found does not belong to it.
    if app.quick_selection_preview.as_ref().is_some_and(|p| (p.doc, p.revision) != (doc.id, revision)) {
        clear(app);
    }
    let Some(preview) = app.quick_selection_preview.as_mut() else {
        let job = spawn(doc.clone(), quick.clone(), app.ctx().clone());
        app.quick_selection_preview = Some(Preview { doc: doc.id, revision, asked: quick, job, shown: None });
        return false;
    };
    if let Some(job) = &preview.job {
        match job.try_recv() {
            Ok(shown) => (preview.shown, preview.job) = (Some(shown), None),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => preview.job = None,
        }
    }
    let shows = preview.shown.is_some();
    if preview.job.is_none() && preview.asked != quick {
        preview.asked = quick.clone();
        let ctx = app.ctx().clone();
        let job = spawn(doc, quick, ctx);
        if let Some(preview) = app.quick_selection_preview.as_mut() {
            preview.job = job;
        }
    }
    shows
}

/// The document, its revision and the `select.quick` stroke a release would run now. `None` where there is no preview: in the
/// web build, for a press that takes the outline instead of painting, and over a floating piece, which the command drops
/// into the layer first.
fn asked_now(app: &PhotocraftApp, stroke: &PaintStroke) -> Option<(Arc<photocraft_doc::Document>, u64, QuickStroke)> {
    let st = app.session.active()?;
    if cfg!(target_arch = "wasm32")
        || photocraft_engine::float_cmds::floating(st).is_some()
        || crate::retouch_ui::quick_selection_moves_outline(app, stroke.start, stroke.modifiers)
    {
        return None;
    }
    let params = crate::retouch_ui::quick_selection_params(app, &stroke.points, stroke.modifiers);
    Some((Arc::clone(&st.doc), st.revision, QuickStroke::of(&app.session, &params)?))
}

/// Works `stroke` out on a thread of its own, which asks `ctx` for a repaint when it is done. `None` when no thread starts:
/// the next pass tries again once the stroke has gone on.
fn spawn(doc: Arc<photocraft_doc::Document>, stroke: QuickStroke, ctx: egui::Context) -> Option<std::sync::mpsc::Receiver<Shown>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let work = move || {
        let _ = tx.send(Shown { selection: stroke.selection(&doc), size: [doc.size.width, doc.size.height] });
        ctx.request_repaint();
    };
    std::thread::Builder::new().name("quick-selection".into()).spawn(work).is_ok().then_some(rx)
}

/// Drops the preview: the stroke ended (committed, cancelled or replaced by another).
pub(crate) fn clear(app: &mut PhotocraftApp) {
    app.quick_selection_preview = None;
}

/// What document `doc` shows now: only while a Quick Selection stroke is being dragged on it, once the first answer is there.
pub(crate) fn live(app: &PhotocraftApp, doc: DocId) -> Option<&Shown> {
    let stroking = crate::canvas::paint_tool::stroking(app).is_some_and(|s| s.tool == Tool::QuickSelection);
    let current = app.session.documents().iter().find(|st| st.doc.id == doc).map(|st| st.revision);
    app.quick_selection_preview.as_ref().filter(|p| stroking && p.doc == doc && current == Some(p.revision)).and_then(|p| p.shown.as_ref())
}

#[cfg(test)]
#[path = "../quick_selection_preview_tests.rs"]
mod quick_selection_preview_tests;
