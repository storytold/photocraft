use craft::behavior::kurbo::Size;
use craft::behavior::{CanvasView, Proposal};
use craft::theme::variant::Tone;
use craft::ui::bars::{Bar, BarKind, StatusItem, StatusMessage, StatusProgress, StatusReadout, StatusValues};
use craft::ui::contract::{Bind, BodyCx, MemoProps, MemoView, Outbox, PaneEdge, Props as _, ShellPane, Show as _, ShowContainer as _};
use craft::ui::display::{Divider, Elide, Shade, Text};
use craft::ui::layout_components::Row;
use craft::ui::primitives::PaintSlot;
use craft::ui::runtime::commands::CommandRef;
use craft::ui::runtime::env::{BodyMode, Env, Label, ShellEntry};
use craft::ui::shell::{ShellRegion, ShellWords};
use craft::ui::text::InvalidZoom;

use super::{PhotocraftApp, chrome_ui};

// ----------------------------------------------------------------------------- status bar

/// A task's progress as the bar's trailing group shows it: its name, how much is done (`None` while it has reported
/// nothing), the cancel button's label, and why it can't be cancelled.
#[derive(Clone, Debug, PartialEq, MemoProps)]
pub(crate) struct Progress {
    pub label: String,
    pub fraction: Option<f32>,
    pub cancel: Option<String>,
    pub refused: Option<String>,
}

impl Progress {
    fn widget(&self) -> StatusProgress {
        let mut progress = StatusProgress::new(self.label.clone(), self.fraction);
        if let Some(cancel) = &self.cancel {
            progress = progress.cancel(cancel.clone());
        }
        if let Some(refused) = &self.refused {
            progress = progress.cancel_refused(refused.clone());
        }
        progress
    }

    /// The task as wide as it gets: its percentage at three digits.
    fn widest(&self) -> Self {
        Progress { fraction: Some(1.0), ..self.clone() }
    }
}

/// Every input of the status bar's body: the readout and the status message.
#[derive(MemoProps)]
struct StatusProps<'a> {
    values: StatusValues,
    item: StatusItem,
    document: Option<Size>,
    file_size: Option<u64>,
    /// The zoom of the active document's main canvas as its last pass showed it, the one view field the readout shows
    /// (a pan leaves it as it is); a document not yet shown has no readout.
    zoom: Option<f64>,
    message: Option<StatusMessage>,
    out: Outbox<'a, StatusEvent>,
}

/// Every input of the status bar's trailing group: the render-path note, the background redraw and the job.
#[derive(MemoProps)]
struct TrailingProps<'a> {
    render_path: Option<StatusMessage>,
    redraw: Option<Progress>,
    job: Option<Progress>,
    out: Outbox<'a, StatusEvent>,
}

/// What a run of the status bar reports.
enum StatusEvent {
    /// The readout's item was picked.
    Item(StatusItem),
    /// The zoom field set the zoom, about the view's centre.
    Zoom(f64),
    /// The zoom field cut an entry to its range.
    InvalidZoom(InvalidZoom),
    /// The job's Cancel was clicked.
    CancelJob,
}

/// Whether the main window shows a status bar: Window › Status Bar is on and the screen mode shows one.
pub(crate) fn shown(app: &PhotocraftApp) -> bool {
    app.ui.panels.status_bar && app.ui.view.shows_status_bar()
}

/// The row of the single status bar, shared with the scroll bars of the one canvas above it.
pub(crate) struct SharedRow {
    /// The room for the scroll bars, the corner included.
    pub scroll: egui::Rect,
    /// What the status bar painted this pass.
    painted: Vec<egui::epaint::ClippedShape>,
}

impl SharedRow {
    /// Paints the status bar again, up to the scroll bars, above the canvas shown since: the canvas's view goes on under
    /// the row (`document_display::show`), and a canvas clips its picture to the view alone.
    pub(crate) fn paint_status(self, ui: &egui::Ui) {
        let part = egui::Rect::everything_left_of(self.scroll.left());
        // The painter of the layer: `ui`'s own would fade shapes it has faded already.
        let painter = ui.ctx().layer_painter(ui.layer_id());
        for shown in self.painted {
            painter.with_clip_rect(shown.clip_rect.intersect(part)).add(shown.shape);
        }
    }
}

/// Lay out the single status bar at the bottom of the dock's document area. Arranged panes have bars of their own
/// ([`pane_status`]). Returns the row where the main window shows one canvas that shares it. With a document window
/// floating it does not: the bar shows the active document, which may be the one in that window.
pub(crate) fn document_area_status(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> Option<SharedRow> {
    let env = Env::of(ui);
    let normal_body = env.get::<ShellEntry>().0.is_some_and(|shell| shell.body_mode() == BodyMode::Normal);
    if !normal_body || !shown(app) || app.home_screen_up() || crate::canvas::document_area::panes_show(app) {
        return None;
    }
    let shared = app.ui.document_windows.floating.is_empty()
        && app.jobs.focus.is_none()
        && crate::jobs_ui::batch_preview_key(app).is_none()
        && crate::canvas::document_area::single_canvas_key(app).is_some();
    let label = env.words::<ShellWords>().status.clone();
    let version = super::region_versions::status_bar(app);
    let mark = PaintSlot::reserve(ui.painter());
    // Reserve the bottom pane every pass, even when its chrome and controls replay.
    let scroll = egui::Panel::bottom(ui.scope_id().with(("document_status", ui.is_sizing_pass())))
        .frame(egui::Frame::NONE)
        .resizable(false)
        .show_separator_line(false)
        .exact_size(env.tokens.size.bar.status)
        .show(ui, |ui| {
            let props = StatusRegion { version, shared, rect: ui.max_rect(), label, app };
            MemoView::new("document_status", props, status_region).show(ui).flatten()
        })
        .inner?;
    Some(SharedRow { scroll, painted: mark.shapes_after(ui.ctx()) })
}

/// The document status pane, versioned like an AppShell status slot and replayable independently of the canvas.
#[derive(MemoProps)]
struct StatusRegion<'a> {
    version: u64,
    shared: bool,
    rect: egui::Rect,
    label: Label,
    #[memo_props(covered_by = "version", reason = "the status version holds the app data the bar shows")]
    app: &'a mut PhotocraftApp,
}

fn status_region(region: &mut StatusRegion<'_>, ui: &mut egui::Ui) -> Option<egui::Rect> {
    let mut scroll = None;
    let pane = ShellPane::new("document_status").edge(PaneEdge::Bottom).at(region.rect);
    ShellRegion::chrome(pane).label(region.label.clone()).show(ui, |ui, _| {
        let step = crate::canvas::scroll_bar_thickness(region.app, ui);
        scroll = (region.shared && region.rect.height() >= step).then_some(region.rect);
        main_status(region.app, ui, scroll.as_mut());
    });
    ui.expand_to_include_rect(region.rect);
    // When Cancel needs the whole row, keep the scroll bars inside the canvas.
    scroll.filter(|room| room.width() > 0.0)
}

/// The document a status bar reads: its values, size, file size and zoom.
struct Readout {
    /// The document whose values these are, and whose status bar item the bar shows and sets (#27867).
    doc: Option<photocraft_doc::DocId>,
    values: StatusValues,
    document: Option<Size>,
    file_size: Option<u64>,
    zoom: Option<f64>,
}

/// The status bar: the zoom readout of the active document and the latest status
/// message, and at the far end the render-path note, the background redraw and the background jobs' progress with
/// Cancel (#210). The surrounding region replays while its version holds. The body and the trailing group each
/// replay separately, so a run that changed only one runs only that one. The bar stays the pane's direct child.
/// It fills the pane's height and centres its content there, where a memoized view around it
/// would be moved down onto the slot row's line and clipped at the window's bottom edge.
pub fn status_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    main_status(app, ui, None);
}

fn main_status(app: &mut PhotocraftApp, ui: &mut egui::Ui, scroll: Option<&mut egui::Rect>) {
    let values = chrome_ui::status_values(app);
    let active = app.session.active();
    let document = active.map(|st| Size::new(st.doc.size.width as f64, st.doc.size.height as f64));
    let file_size = active.and_then(|st| app.document_file_size(st));
    let zoom = app
        .session
        .active_index()
        .and_then(|idx| crate::canvas::tools::birds_eye_view(app, idx))
        .map(|overview| overview.original().zoom)
        .or_else(|| crate::canvas::active_view(app).map(|view| view.zoom));
    let doc = active.map(|st| st.doc.id);
    if let Some(zoom) = readout_bar(app, ui, &Readout { doc, values, document, file_size, zoom }, scroll)
        && let Some(i) = app.session.active_index()
    {
        let ppp = app.canvas_ppp();
        app.ui.views[i].set_zoom(zoom, ppp);
    }
}

/// The bar of [`status_bar`] over `readout`. Returns the zoom its field set.
fn readout_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, readout: &Readout, scroll: Option<&mut egui::Rect>) -> Option<f64> {
    let job = crate::jobs_ui::status_job(app);
    let active = readout.doc;
    let item = chrome_ui::status_item(&app.ui.chrome, active);
    let message =
        (!app.ui.status.is_empty()).then(|| StatusMessage::new(app.ui.status.clone()).tone(if app.ui.status_error { Tone::Warn } else { Tone::Neutral }));
    let render_path = chrome_ui::render_path_label(app)
        .map(|(label, tip, command)| StatusMessage::new(label).tone(Tone::Warn).command(CommandRef::new(command)).tooltip(tip));
    let redraw = crate::background_redraw::progress(app);
    let progress = job.as_ref().map(|(_, progress)| progress.clone());
    // The bar may run each group more than once in a pass (it measures the trailing group first); each run sends into
    // its group's outbox, and the last of each kind of event applies below.
    let (mut body_sent, mut trailing_sent) = (Vec::new(), Vec::new());
    let trailing = |ui: &mut egui::Ui, _: &mut BodyCx<'_>| {
        // With nothing to show the group takes no room, and the framework runs a view its empty clip hides in every
        // pass: show none then.
        if render_path.is_none() && redraw.is_none() && progress.is_none() {
            return;
        }
        let props = TrailingProps { render_path: render_path.clone(), redraw: redraw.clone(), job: progress.clone(), out: Outbox::new(&mut trailing_sent) };
        let _ = MemoView::new("status-bar-trailing", props, trailing_view).show(ui);
    };
    let mut body = |ui: &mut egui::Ui, _: &mut BodyCx<'_>| {
        let props = StatusProps {
            values: readout.values.clone(),
            item,
            document: readout.document,
            file_size: readout.file_size,
            zoom: readout.zoom,
            message: message.clone(),
            out: Outbox::new(&mut body_sent),
        };
        let _ = MemoView::new("status-bar", props, body_view).show(ui);
    };
    let bar = Bar::new("", BarKind::Status);
    if let Some(room) = scroll {
        // The scroll bar starts where the readouts end. Keep that place steady: short notices fit in 22 thicknesses of a
        // scroll bar, and a task is measured at its widest. Longer content leaves the scroll bar its two arrows, the
        // corner and five thicknesses of track, except a trailing group that needs more: a task's Cancel stays in view.
        let step = crate::canvas::scroll_bar_thickness(app, ui);
        let (redraw, job) = (redraw.as_ref().map(Progress::widest), progress.as_ref().map(Progress::widest));
        let mut unsent = Vec::new();
        let mut widest = |ui: &mut egui::Ui, _: &mut BodyCx<'_>| {
            if render_path.is_some() || redraw.is_some() || job.is_some() {
                let out = Outbox::new(&mut unsent);
                trailing_view(&mut TrailingProps { render_path: render_path.clone(), redraw: redraw.clone(), job: job.clone(), out }, ui);
            }
        };
        let group = Bar::new("", BarKind::Status).trailing(&mut widest).measure_in(ui, Proposal::Ideal, |_, _| {}).x;
        let ideal = Bar::new("", BarKind::Status).trailing(&mut widest).measure_in(ui, Proposal::Ideal, &mut body).x;
        let most = (room.width() - 8.0 * step).max(group);
        // Where the group and one bar do not fit side by side, the status part takes the whole room and the canvas
        // keeps its own scroll bars (an exact end: no sliver of room is left over by float rounding).
        let whole = group + step > room.width();
        let width = if whole { room.width() } else { ideal.max(22.0 * step).min(most) };
        let mut controls = *room;
        controls.set_width(width);
        room.min.x = if whole { room.max.x } else { controls.right() };
        bar.trailing(trailing).show_at(ui, controls, body);
    } else {
        bar.trailing(trailing).show(ui, body);
    }
    let (mut picked, mut edited, mut invalid_zoom, mut cancelled) = (None, None, None, false);
    for event in body_sent.into_iter().chain(trailing_sent) {
        match event {
            StatusEvent::Item(item) => picked = Some(item),
            StatusEvent::Zoom(new) => edited = Some(new),
            StatusEvent::InvalidZoom(invalid) => invalid_zoom = Some(invalid),
            StatusEvent::CancelJob => cancelled = true,
        }
    }
    if let Some(picked) = picked {
        chrome_ui::set_status_item(&mut app.ui.chrome, active, picked);
    }
    if cancelled && let Some((id, _)) = &job {
        crate::jobs_ui::cancel(app, *id);
    }
    chrome_ui::zoom_alert(app, invalid_zoom);
    edited
}

/// The status bar of an arranged pane, over all of `rect` (#28304): the readout of the document of `host`, as a floating
/// window's ([`document_window_status`]), and with `window_info` also what [`status_bar`] shows beside its readout.
/// Returns a view the zoom field set.
pub(crate) fn pane_status(
    app: &mut PhotocraftApp,
    ui: &mut egui::Ui,
    rect: egui::Rect,
    host: crate::canvas::CanvasHost,
    view: Option<CanvasView>,
    window_info: bool,
) -> Option<CanvasView> {
    let label = Env::of(ui).words::<ShellWords>().status.clone();
    // In a bottom pane the bar takes the pane's height; on its own it is taller than the row and cut off by it.
    let pane = ShellPane::new("pane_status").edge(PaneEdge::Bottom).at(rect);
    let mut edited = None;
    ShellRegion::chrome(pane).label(label).show(ui, |ui, _| {
        if !window_info {
            edited = document_window_status(app, ui, host, view);
            return;
        }
        let document = app.session.documents().get(host.idx);
        let readout = Readout {
            doc: document.map(|st| st.doc.id),
            values: chrome_ui::status_values_of(app, host.idx),
            document: document.map(|st| Size::new(st.doc.size.width as f64, st.doc.size.height as f64)),
            file_size: document.and_then(|st| app.document_file_size(st)),
            zoom: view.map(|view| crate::canvas::tools::floating_status_zoom(app, host, view.zoom)),
        };
        if let Some(zoom) = readout_bar(app, ui, &readout, None)
            && let Some(mut zoomed) = view
        {
            zoomed.zoom = zoom;
            edited = Some(zoomed);
        }
    });
    edited
}

/// The status bar's trailing group, in a row of its own centred down the bar's height, so its members stand on the
/// body's line: the bar's end region lays its children out from its top, and a memoized view's content is a layout
/// room the bar's row does not reach into (#16352).
fn trailing_view(props: &mut TrailingProps<'_>, ui: &mut egui::Ui) {
    let centred = ui.layout().with_cross_align(egui::Align::Center);
    ui.with_layout(centred, |ui| Row::new().show(ui, |ui, _| trailing_members(props, ui)));
}

/// The members of the status bar's trailing group: the render-path note, the background redraw and the job.
fn trailing_members(props: &mut TrailingProps<'_>, ui: &mut egui::Ui) {
    if let Some(shown) = &props.render_path {
        shown.show(ui);
    }
    if let Some(progress) = &props.redraw {
        progress.widget().show(ui);
    }
    if let Some(progress) = &props.job
        && progress.widget().show(ui).cancelled
    {
        props.out.send(StatusEvent::CancelJob);
    }
}

/// The status bar's body, in a row of its own: a memoized view's content is a layout room the bar's row does not reach
/// into, so without it the message would sit at the top of the bar instead of on the readout's line (#16352).
fn body_view(props: &mut StatusProps<'_>, ui: &mut egui::Ui) {
    Row::new().show(ui, |ui, _| body_members(props, ui));
}

/// The members of the status bar's body: the readout, or "No document", and the status message.
fn body_members(props: &mut StatusProps<'_>, ui: &mut egui::Ui) {
    match (props.document, props.zoom) {
        (Some(size), Some(zoom)) => {
            let out = StatusReadout::new(Bind::given(zoom), size, props.item, &props.values).clamp_out_of_range(true).colon_ratio(true).show(ui);
            file_size_readout(ui, props.item, props.file_size);
            if let Some(picked) = out.item {
                props.out.send(StatusEvent::Item(picked));
            }
            if let Some(zoom) = out.zoom_edits.value() {
                props.out.send(StatusEvent::Zoom(*zoom));
            }
            if let Some(invalid) = out.invalid_zoom {
                props.out.send(StatusEvent::InvalidZoom(invalid));
            }
        }
        (Some(_), None) => {}
        (None, _) => {
            StatusMessage::new(tl!("No document")).show(ui);
        }
    }
    // A command run with no document open still reports here (#1567: File › Automate › Batch).
    if let Some(shown) = &props.message {
        shown.show(ui);
    }
}

fn file_size_readout(ui: &mut egui::Ui, item: StatusItem, bytes: Option<u64>) {
    if item == StatusItem::DocumentDimensions
        && let Some(bytes) = bytes
    {
        let size = Env::of(ui).format().integer(bytes);
        let label = crate::i18n::trn(crate::i18n::current(), bytes, "{size} byte on disk", "{size} bytes on disk");
        Divider::vertical().show(ui);
        Text::new(crate::i18n::fmt(&label, &[("size", &size)])).shade(Shade::Muted).elide(Elide::End).show(ui);
    }
}

/// The status bar of a floating document window: the readout of its own document `doc` (the zoom field, then that
/// document's item, which the main status bar shows too while it is active, #27867), as the reference application's floating
/// document windows have along their bottom (#16415). `view` is the window's canvas as its last pass showed it; a window
/// not shown yet has an empty bar. Returns a view the zoom field set.
pub(crate) fn document_window_status(
    app: &mut PhotocraftApp,
    ui: &mut egui::Ui,
    host: crate::canvas::CanvasHost,
    view: Option<CanvasView>,
) -> Option<CanvasView> {
    let doc = host.idx;
    let values = chrome_ui::status_values_of(app, doc);
    let id = app.session.documents().get(doc).map(|st| st.doc.id);
    let item = chrome_ui::status_item(&app.ui.chrome, id);
    let document = app.session.documents().get(doc);
    let size = document.map(|st| Size::new(st.doc.size.width as f64, st.doc.size.height as f64));
    let file_size = document.and_then(|st| app.document_file_size(st));
    let (mut picked, mut edited, mut invalid_zoom) = (None, None, None);
    Bar::new("", BarKind::Status).show(ui, |ui, _| {
        if let (Some(size), Some(view)) = (size, view) {
            let zoom = crate::canvas::tools::floating_status_zoom(app, host, view.zoom);
            let out = StatusReadout::new(Bind::given(zoom), size, item, &values).clamp_out_of_range(true).colon_ratio(true).show(ui);
            file_size_readout(ui, item, file_size);
            picked = out.item;
            edited = out.zoom_edits.value().map(|zoom| {
                let mut zoomed = view;
                zoomed.zoom = *zoom;
                zoomed
            });
            invalid_zoom = out.invalid_zoom;
        }
    });
    if let Some(picked) = picked {
        chrome_ui::set_status_item(&mut app.ui.chrome, id, picked);
    }
    chrome_ui::zoom_alert(app, invalid_zoom);
    edited
}

#[cfg(test)]
#[path = "status_bar_zoom_alert_tests.rs"]
mod zoom_alert_tests;
