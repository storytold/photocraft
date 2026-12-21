//! #16851: local image workspace. Uses native document commands and an independent canvas.
use crate::PhotocraftApp;
use craft::behavior::geometry::{CropBox, CropGuide, GuideShow};
use craft::behavior::kurbo::Rect as Rect64;
use craft::behavior::{PixelSize, ZoomScheme};
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::canvas::{CropOverlay, PixelRect, RasterSource, ViewCommands};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{FullWindowCanvas, FullWindowView};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::pickers::Select;
use craft::ui::primitives::Revision;
use craft::ui::runtime::commands::{CommandSet as _, CommandState, Commands as _};
use craft::ui::text::NumberField;
use photocraft_engine::color_cmds::ColorExt;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub switch_visible: bool,
    pub crop: [f64; 4],
    pub angle: f64,
    pub zoom: f64,
    pub straighten: bool,
    pub ratio: usize,
    #[serde(skip)]
    versions_open: bool,
    #[serde(skip)]
    frame_undo: Vec<Frame>,
    #[serde(skip)]
    frame_redo: Vec<Frame>,
    #[serde(skip)]
    gesture_before: Option<Frame>,
    #[serde(skip)]
    image_key: Option<(u64, u64, usize)>,
    #[serde(skip)]
    pub view: FullWindowView,
    #[serde(skip)]
    capped_fit: bool,
    #[serde(skip)]
    pending_close: Option<(String, serde_json::Value)>,
    #[serde(skip)]
    close_applying: Option<photocraft_engine::ai_editor_cmds::PublicationReceipt>,
    #[serde(skip)]
    pending_home: Option<photocraft_engine::ai_editor_cmds::PublicationReceipt>,
    #[serde(skip)]
    command_root: Option<egui::Id>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            switch_visible: true,
            crop: [0.0, 0.0, 1.0, 1.0],
            angle: 0.0,
            zoom: 0.0,
            straighten: false,
            ratio: 0,
            versions_open: false,
            frame_undo: Vec::new(),
            frame_redo: Vec::new(),
            gesture_before: None,
            image_key: None,
            view: FullWindowView::new(),
            capped_fit: false,
            pending_close: None,
            close_applying: None,
            pending_home: None,
            command_root: None,
        }
    }
}

/// Pending frame changes are view edits: they can be undone without changing image pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    crop: [f64; 4],
    angle: f64,
    ratio: usize,
}
impl State {
    fn frame(&self) -> Frame {
        Frame { crop: self.crop, angle: self.angle, ratio: self.ratio }
    }
    fn restore_frame(&mut self, frame: Frame) {
        self.crop = frame.crop;
        self.angle = frame.angle;
        self.ratio = frame.ratio;
    }
    fn remember_frame(&mut self, before: Frame) {
        if self.frame() == before {
            return;
        }
        // Bound transient pointer/key history independently from the existing pixel History budget.
        if self.frame_undo.len() == 64 {
            self.frame_undo.remove(0);
        }
        self.frame_undo.push(before);
        self.frame_redo.clear();
    }
    fn undo_frame(&mut self) -> bool {
        let Some(previous) = self.frame_undo.pop() else {
            return false;
        };
        self.frame_redo.push(self.frame());
        self.restore_frame(previous);
        true
    }
    fn redo_frame(&mut self) -> bool {
        let Some(next) = self.frame_redo.pop() else {
            return false;
        };
        self.frame_undo.push(self.frame());
        self.restore_frame(next);
        true
    }
}
const RATIOS: [(&str, f64); 15] = [
    ("Freeform", 0.0),
    ("1:1", 1.0),
    ("4:3", 4.0 / 3.0),
    ("16:9", 16.0 / 9.0),
    ("3:4", 3.0 / 4.0),
    ("8:1", 8.0),
    ("4:1", 4.0),
    ("21:9", 21.0 / 9.0),
    ("5:4", 5.0 / 4.0),
    ("3:2", 1.5),
    ("4:5", 0.8),
    ("2:3", 2.0 / 3.0),
    ("9:16", 9.0 / 16.0),
    ("1:4", 0.25),
    ("1:8", 0.125),
];

#[derive(Clone)]
struct Preview {
    key: (u64, u64, usize),
    image: egui::TextureHandle,
    owner: std::sync::Weak<photocraft_doc::Document>,
}

fn run(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) -> bool {
    let ctx = app.ctx().clone();
    match crate::menus::invoke(app, &ctx, id, params) {
        Ok(reply) => {
            crate::notices::io_result_warnings(app, &reply, tl!("Image workspace"));
            true
        }
        Err(error) => {
            crate::notices::error(app, error);
            false
        }
    }
}

/// A field is separately named for accessibility, rather than relying on a painted canvas handle.
fn number(ui: &mut egui::Ui, label: &str, value: &mut f64, range: std::ops::RangeInclusive<f64>) {
    let shown = NumberField::new(label.to_owned(), Bind::given(Some(*value))).range(range).show(ui);
    if let Some(Some(next)) = shown.events.value() {
        *value = *next;
    }
}

pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let shown = Stack::new().fill().command_scope(ViewCommands::SCOPE).show(ui, |ui, _| show_body(app, ui));
    app.ui.image_workspace.command_root = Some(shown.output.id);
}

fn show_body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    header(app, ui);
    if !app.session.image_workspace_active() {
        return;
    }
    navigation(app, ui);
    let Some(doc) = app.session.image_workspace_document().cloned() else {
        ui.label(tl!("Choose an image from Home, then open this workspace."));
        return;
    };
    let key = (doc.id.0, app.session.image_workspace_revision(), std::sync::Arc::as_ptr(&doc) as usize);
    if app.ui.image_workspace.image_key != Some(key) {
        app.ui.image_workspace.image_key = Some(key);
        app.ui.image_workspace.view = FullWindowView::new();
        app.ui.image_workspace.crop = [0.0, 0.0, f64::from(doc.size.width), f64::from(doc.size.height)];
        app.ui.image_workspace.angle = 0.0;
        app.ui.image_workspace.ratio = 0;
        app.ui.image_workspace.frame_undo.clear();
        app.ui.image_workspace.frame_redo.clear();
        app.ui.image_workspace.gesture_before = None;
    }
    let versions = app.session.image_workspace_versions().to_vec();
    let row = ui.spacing().interact_size.y.max(28.0) + ui.spacing().item_spacing.y;
    let height = (ui.available_height() - row * 3.5).max(1.0);
    let (area, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
    let rail = area.width().min(112.0);
    let mut modes = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("image-modes")
            .max_rect(egui::Rect::from_min_size(egui::pos2(area.left(), area.center().y - row), egui::vec2(rail, row * 2.0))),
    );
    if ToggleButton::new(tl!("Crop and expand"), Bind::given(!app.ui.image_workspace.versions_open)).show(&mut modes).value().is_some() {
        app.ui.image_workspace.versions_open = false;
    }
    if ToggleButton::new(tl!("Versions"), Bind::given(app.ui.image_workspace.versions_open)).show(&mut modes).value().is_some() {
        app.ui.image_workspace.versions_open = true;
    }
    let mut image = ui.new_child(egui::UiBuilder::new().id_salt("image-canvas").max_rect(area.shrink2(egui::vec2(rail.min(area.width() * 0.25), 0.0))));
    canvas(app, &mut image, &doc, key);
    if app.ui.image_workspace.versions_open {
        version_strip(app, ui, &versions);
    } else {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            edit_bar(app, ui);
            frame_options(app, ui, &doc);
            frame_fields(app, ui, &doc);
        });
    }
}

fn home(app: &mut PhotocraftApp) {
    if run(app, "workspace.image.leave", json!({})) {
        if app.session.image_workspace_publishing() {
            app.ui.image_workspace.pending_home = app.session.image_workspace_publication_receipt();
        } else if !app.session.image_workspace_active() {
            app.ui.chrome.reveal_home(app.session.documents().len());
        }
    }
}

// Equal side slots keep the central control on the window centre regardless of label lengths.
fn bar(ui: &mut egui::Ui) -> [egui::Ui; 3] {
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y.max(32.0));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    std::array::from_fn(|i| {
        let width = size.x / 3.0;
        let slot = egui::Rect::from_min_size(rect.min + egui::vec2(width * i as f32, 0.0), egui::vec2(width, size.y));
        let layout = match i {
            0 => egui::Layout::left_to_right(egui::Align::Center),
            1 => egui::Layout::top_down(egui::Align::Center),
            _ => egui::Layout::right_to_left(egui::Align::Center),
        };
        ui.new_child(egui::UiBuilder::new().max_rect(slot).layout(layout))
    })
}

fn header(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let [mut left, mut center, mut right] = bar(ui);
    let enabled = !app.session.image_workspace_publishing();
    if Button::new(tl!("Home")).enabled(enabled).show(&mut left).clicked() {
        home(app);
    }
    if Button::new(tl!("Return to document")).enabled(enabled).show(&mut left).clicked() {
        run(app, "workspace.image.leave", json!({}));
    }
    center.heading(tl!("Image workspace"));
    if Button::new(tl!("Download PNG")).enabled(app.session.image_workspace_document().is_some()).show(&mut right).clicked() {
        let ctx = ui.ctx().clone();
        if let Err(error) = crate::menus::invoke(app, &ctx, "workspace.image.download", json!({})) {
            crate::notices::error(app, error);
        }
    }
}

fn navigation(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let [mut left, mut center, mut right] = bar(ui);
    if Button::new(tl!("Edit new")).enabled(!app.session.image_workspace_publishing()).show(&mut left).clicked() {
        home(app);
    }
    zoom_bar(app, &mut center);
    for (label, id) in [(tl!("Redo"), "edit.redo"), (tl!("Undo"), "edit.undo")] {
        if Button::new(label).enabled(history_enabled(app, id).unwrap_or(false)).show(&mut right).clicked() {
            run(app, id, json!({}));
        }
    }
}

pub(crate) fn history_command(app: &PhotocraftApp, id: &str) -> Option<&'static str> {
    if !app.session.image_workspace_active() {
        return None;
    }
    match id {
        "edit.undo" => Some("workspace.image.undo"),
        "edit.redo" => Some("workspace.image.redo"),
        _ => None,
    }
}

pub(crate) fn history_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let command = history_command(app, id)?;
    let state = &app.ui.image_workspace;
    let pending = if id == "edit.undo" { !state.frame_undo.is_empty() } else { !state.frame_redo.is_empty() };
    Some(!app.session.image_workspace_publishing() && (pending || app.session.is_enabled(command)))
}

pub(crate) fn step_frame(app: &mut PhotocraftApp, id: &str) -> bool {
    if app.session.image_workspace_publishing() {
        return false;
    }
    if id == "edit.undo" { app.ui.image_workspace.undo_frame() } else { app.ui.image_workspace.redo_frame() }
}

fn edit_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let before = app.ui.image_workspace.frame();
    let _ = Row::new().show(ui, |ui, _| {
        for (label, id, params) in [
            (tl!("Turn left"), "workspace.image.rotate", json!({"direction":"left"})),
            (tl!("Turn right"), "workspace.image.rotate", json!({"direction":"right"})),
            (tl!("Flip horizontally"), "workspace.image.flip", json!({"axis":"horizontal"})),
            (tl!("Flip vertically"), "workspace.image.flip", json!({"axis":"vertical"})),
        ] {
            if Button::new(label).enabled(app.session.is_enabled(id)).show(ui).clicked() {
                run(app, id, params);
            }
        }
        if Button::new(tl!("Straighten")).show(ui).clicked() {
            app.ui.image_workspace.straighten = true;
        }
        number(ui, tl!("Angle"), &mut app.ui.image_workspace.angle, -180.0..=180.0);
    });
    app.ui.image_workspace.remember_frame(before);
}

fn frame_fields(app: &mut PhotocraftApp, ui: &mut egui::Ui, doc: &photocraft_doc::Document) {
    let before_fields = app.ui.image_workspace.frame();
    let _ = Row::new().show(ui, |ui, _| {
        for (label, index, range) in [(tl!("Width"), 2, 1.0..=300000.0), (tl!("Height"), 3, 1.0..=300000.0)] {
            number(ui, label, &mut app.ui.image_workspace.crop[index], range);
        }
        let state = &mut app.ui.image_workspace;
        if let Some((_, ratio)) = RATIOS.get(state.ratio).filter(|(_, ratio)| *ratio > 0.0) {
            let [_, _, width, height] = state.crop;
            if width != before_fields.crop[2] || height != before_fields.crop[3] {
                let [w, h] = geometry::constrain(width, height, *ratio, width != before_fields.crop[2]);
                state.crop[2] = w;
                state.crop[3] = h;
            }
        }
        if Button::new(tl!("Swap dimensions")).show(ui).clicked() {
            let [x, y, w, h] = app.ui.image_workspace.crop;
            app.ui.image_workspace.crop = [x + (w - h) * 0.5, y + (h - w) * 0.5, h, w];
            app.ui.image_workspace.ratio = RATIOS.iter().position(|(_, ratio)| (*ratio - h / w).abs() < f64::EPSILON * 8.0).unwrap_or(0);
        }
        let changed = app.ui.image_workspace.crop != [0.0, 0.0, f64::from(doc.size.width), f64::from(doc.size.height)] || app.ui.image_workspace.angle != 0.0;
        if Button::new(tl!("Apply crop")).enabled(changed).show(ui).clicked() {
            let [x, y, width, height] = app.ui.image_workspace.crop;
            run(
                app,
                "workspace.image.crop",
                json!({"x":x.round(),"y":y.round(),"width":width.round(),"height":height.round(),"angle":app.ui.image_workspace.angle}),
            );
        }
        if Button::new(tl!("Reset frame")).show(ui).clicked() {
            app.ui.image_workspace.crop = [0.0, 0.0, f64::from(doc.size.width), f64::from(doc.size.height)];
            app.ui.image_workspace.angle = 0.0;
            app.ui.image_workspace.ratio = 0;
        }
    });
    app.ui.image_workspace.remember_frame(before_fields);
}

fn frame_options(app: &mut PhotocraftApp, ui: &mut egui::Ui, doc: &photocraft_doc::Document) {
    let before_ratio = app.ui.image_workspace.frame();
    let _ = Row::new().show(ui, |ui, _| {
        let mut chosen = None;
        for (index, (label, _)) in RATIOS.iter().take(5).enumerate() {
            if ToggleButton::new(tl!(label), Bind::given(app.ui.image_workspace.ratio == index)).show(ui).value().is_some() {
                chosen = Some(index);
            }
        }
        let entries: Vec<_> = RATIOS.iter().enumerate().skip(5).map(|(index, (label, _))| Entry::new(index, tl!(label).to_owned())).collect();
        let more = Select::new(tl!("More"), Bind::given(app.ui.image_workspace.ratio), &entries).unlisted_label(tl!("More").to_owned()).show(ui);
        if let Some(index) = chosen.or_else(|| more.events.committed().copied())
            && let Some((_, ratio)) = RATIOS.get(index)
        {
            app.ui.image_workspace.ratio = index;
            if *ratio > 0.0 {
                app.ui.image_workspace.crop = geometry::centered(doc.size.width, doc.size.height, *ratio);
            }
        }
        ui.label(if app.ui.image_workspace.straighten { tl!("Drag along an edge to straighten it.") } else { tl!("Drag a frame handle to crop or expand.") });
    });
    app.ui.image_workspace.remember_frame(before_ratio);
}

fn zoom_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let _ = Row::new().show(ui, |ui, cx| {
        while let Some((command, _)) = cx.take_command::<ViewCommands>() {
            apply_zoom(&mut app.ui.image_workspace, command, ui.pixels_per_point());
        }
        let enabled = app.session.image_workspace_document().is_some();
        for command in ZOOM_COMMANDS {
            cx.publish(command, CommandState::new().enabled(enabled));
        }
        let entries = [
            Entry::new(0, tl!("Zoom in").to_owned()),
            Entry::new(1, tl!("Zoom out").to_owned()),
            Entry::new(2, "100%"),
            Entry::new(3, "200%"),
            Entry::new(4, tl!("Fit on screen").to_owned()),
            Entry::new(5, tl!("Fill screen").to_owned()),
        ];
        let label = format!("{:.0}%", app.ui.image_workspace.view.zoom_percent());
        if let Some(index) = Select::new(tl!("Zoom"), Bind::given(usize::MAX), &entries).unlisted_label(label).show(ui).events.committed().copied()
            && let Some(command) = ZOOM_COMMANDS.get(index)
        {
            apply_zoom(&mut app.ui.image_workspace, *command, ui.pixels_per_point());
        }
    });
}

/// FullWindowView treats a custom zoom as manual. Track the workspace ceiling separately so
/// resizing the window can still refit the image until the user zooms or pans.
fn fit_canvas(state: &mut State, ui: &egui::Ui, size: PixelSize) -> Option<craft::behavior::CanvasView> {
    if !state.view.is_fit() && !state.capped_fit {
        return None;
    }
    let ppp = ui.pixels_per_point();
    state.view = state.view.settled(ui.available_rect_before_wrap(), size, ppp, &ZoomScheme::PHOTOSHOP);
    state.view.apply(ViewCommands::FitOnScreen);
    let limit = geometry::fit_limit(size.width, size.height);
    if state.view.device_zoom() <= limit {
        return None;
    }
    state.view.set_device_zoom(limit);
    Some(state.view.view())
}

fn canvas(app: &mut PhotocraftApp, ui: &mut egui::Ui, doc: &photocraft_doc::Document, key: (u64, u64, usize)) {
    let display = match app.session.color().canvas_display(doc) {
        Ok(display) => display,
        Err(error) => {
            ui.label(error.to_string());
            return;
        }
    };
    let source = Picture { doc, display, key };
    let checker = crate::canvas::document_display::checkerboard(app);
    let state = &mut app.ui.image_workspace;
    let [x, y, w, h] = state.crop;
    let frame = CropBox::new(Rect64::new(x, y, x + w, y + h), state.angle);
    let mut next = frame;
    let mut apply = false;
    let mut discard = false;
    let straightening = state.straighten;
    let before_overlay = state.frame();
    let mut dragging = false;
    let ratio = RATIOS.get(state.ratio).map(|(_, ratio)| *ratio).filter(|ratio| *ratio > 0.0);
    let mut ended = false;
    let fitted = fit_canvas(state, ui, source.size());
    let mut canvas = FullWindowCanvas::new(Bind::bound(&mut state.view), &source).controls(|ui, at| {
        if state.versions_open {
            return;
        }
        let mut overlay = CropOverlay::new(tl!("Crop frame"), Bind::bound(&mut next)).id_salt(key).guide((CropGuide::Thirds, 0)).guide_show(GuideShow::Always);
        if let Some(ratio) = ratio {
            overlay = overlay.ratio(ratio);
        }
        if straightening {
            overlay = overlay.straighten();
        }
        let output = overlay.show_at(ui, at);
        if let Some(value) = output.edit.value() {
            next = *value;
        }
        if let Some(angle) = output.straightened {
            next.angle = angle;
        }
        dragging |= output.dragging;
        ended |= output.straighten_ended;
        apply |= output.apply.is_some();
        discard |= output.discard;
    });
    if let Some(checker) = checker {
        canvas = canvas.checkerboard(checker);
    }
    canvas.show(ui);
    // A wheel zoom or a pan ends Fit, even when the workspace supplied its own ceiling.
    state.capped_fit = fitted.is_some_and(|before| before.zoom == state.view.view().zoom && before.center == state.view.view().center);
    state.crop = [next.rect.x0, next.rect.y0, next.rect.width(), next.rect.height()];
    state.angle = next.angle;
    if dragging {
        state.gesture_before.get_or_insert(before_overlay);
    } else {
        let before = state.gesture_before.take().unwrap_or(before_overlay);
        state.remember_frame(before);
    }
    state.zoom = state.view.device_zoom();
    if ended {
        state.straighten = false;
    }
    if discard {
        let before = state.frame();
        state.crop = [0.0, 0.0, f64::from(doc.size.width), f64::from(doc.size.height)];
        state.angle = 0.0;
        state.ratio = 0;
        state.remember_frame(before);
    }
    #[cfg(test)]
    {
        let corners = next.corners().map(|point| state.view.view().to_screen(point));
        ui.ctx().data_mut(|data| data.insert_temp(egui::Id::unique("image-workspace-painted-corners"), corners));
    }
    if apply {
        let [x, y, width, height] = state.crop;
        let angle = state.angle;
        run(app, "workspace.image.crop", json!({"x":x.round(),"y":y.round(),"width":width.round(),"height":height.round(),"angle":angle}));
    }
}

fn version_strip(app: &mut PhotocraftApp, ui: &mut egui::Ui, versions: &[std::sync::Arc<photocraft_doc::Document>]) {
    if !versions.is_empty() {
        let _ = Row::new().show(ui, |ui, _| {
            for (index, version) in versions.iter().enumerate() {
                ui.vertical(|ui| {
                    let id = ui.scope_id().with(("workspace-version-preview", index));
                    let display = match app.session.color().canvas_display(version) {
                        Ok(display) => display,
                        Err(error) => {
                            ui.label(error.to_string());
                            return;
                        }
                    };
                    let key = (version.id.0, display.key, std::sync::Arc::as_ptr(version) as usize);
                    let cached = ui.ctx().data(|data| data.get_temp::<Preview>(id));
                    let preview = match cached {
                        Some(cached) if cached.key == key && cached.owner.ptr_eq(&std::sync::Arc::downgrade(version)) => cached,
                        _ => {
                            let buffer = photocraft_compose::thumbnail_buffer(version, 64);
                            let pixels = display.to_rgba8(&buffer);
                            let image = egui::ColorImage::from_rgba_unmultiplied([pixels.width as usize, pixels.height as usize], &pixels.pixels);
                            let value = Preview {
                                key,
                                owner: std::sync::Arc::downgrade(version),
                                image: ui.ctx().load_texture("workspace-version-preview", image, egui::TextureOptions::LINEAR),
                            };
                            ui.ctx().data_mut(|data| data.insert_temp(id, value.clone()));
                            value
                        }
                    };
                    ui.add(
                        egui::Image::new((preview.image.id(), preview.image.size_vec2())).fit_to_exact_size(egui::vec2(64.0, 64.0)).maintain_aspect_ratio(true),
                    );
                    let label = crate::i18n::fmt(tl!("Version {n}"), &[("n", &(index + 1).to_string())]);
                    if ToggleButton::new(label, Bind::given(index == app.session.image_workspace_selected_version())).show(ui).value().is_some() {
                        run(app, "workspace.image.version", json!({"index":index}));
                    }
                });
            }
        });
    }
}

/// Ask before publishing isolated pixels. Merely opening or cancelling a close question never
/// changes a source layer or its History; Save is the user's explicit apply decision.
pub(crate) fn intercept_close(app: &mut PhotocraftApp, id: &str, params: &serde_json::Value) -> bool {
    use craft::ui::dialog::{HostedUnsavedChangesDialog, UnsavedChangesDialog};
    if id == "file.exit" && app.window_lost {
        return false;
    }
    if !matches!(id, "file.closeAll" | "file.exit") || !app.session.image_workspace_active() {
        return false;
    }
    // The ordinary source prompt may issue file.close. Release the workspace
    // gate first, without publishing a retained image into an empty session.
    if !app.session.image_workspace_dirty() {
        if !app.session.documents().is_empty() {
            return !run(app, "workspace.image.leave", json!({}));
        }
        return false;
    }
    if app.ui.image_workspace.pending_close.is_none() {
        if app.framework.dialogs.is_open::<HostedUnsavedChangesDialog>() {
            return true;
        }
        app.ui.image_workspace.pending_close = Some((id.to_owned(), params.clone()));
        let scope = if id == "file.exit" { craft::quit::CloseScope::Quit } else { craft::quit::CloseScope::Close };
        app.framework.dialogs.open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(scope, tl!("Image workspace").to_owned())));
    }
    true
}

pub(crate) fn take_close(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    use craft::quit::CloseAnswer;
    use craft::ui::dialog::{DialogResult, HostedUnsavedChangesDialog};
    if app.ui.image_workspace.pending_home.is_some()
        && !app.session.image_workspace_publishing()
        && let Some(receipt) = app.ui.image_workspace.pending_home.take()
        && app.session.image_workspace_publication_succeeded(&receipt)
        && !app.session.image_workspace_active()
    {
        app.ui.chrome.reveal_home(app.session.documents().len());
    }
    if app.ui.image_workspace.pending_close.is_none() {
        return false;
    }
    if app.file_dialog_open() || app.save_options_open() || app.saving() {
        return true;
    }
    if app.ui.image_workspace.close_applying.is_some() {
        if app.session.image_workspace_publishing() {
            return true;
        }
        let receipt = app.ui.image_workspace.close_applying.take();
        let pending = app.ui.image_workspace.pending_close.take();
        // Failure/cancellation leaves the isolated image active and recoverable. The existing
        // jobs UI reports the actual result; never close its source on a queued acknowledgement.
        if receipt.as_ref().is_some_and(|receipt| app.session.image_workspace_publication_succeeded(receipt))
            && !app.session.image_workspace_active()
            && let Some((id, params)) = pending
            && let Err(error) = crate::menus::invoke(app, ctx, &id, params)
        {
            crate::notices::error(app, error);
        }
        return true;
    }
    let Some(result) = app.framework.dialogs.take::<HostedUnsavedChangesDialog>() else {
        return true;
    };
    let Some((id, params)) = app.ui.image_workspace.pending_close.take() else {
        return true;
    };
    let command = match result {
        DialogResult::Ok(answer) => match answer.answer {
            CloseAnswer::Save => "workspace.image.leave",
            CloseAnswer::DontSave => "workspace.image.discard",
            CloseAnswer::Cancel => return true,
        },
        _ => return true,
    };
    if run(app, command, json!({})) {
        if app.session.image_workspace_publishing() {
            app.ui.image_workspace.pending_close = Some((id, params));
            app.ui.image_workspace.close_applying = app.session.image_workspace_publication_receipt();
        } else if !app.session.image_workspace_active()
            && let Err(error) = crate::menus::invoke(app, ctx, &id, params)
        {
            crate::notices::error(app, error);
        }
    }
    true
}

/// The same registered Download command handles the native picker without exposing a second
/// untyped export path. The chosen image is captured before the asynchronous picker opens.
pub(crate) fn invoke(app: &mut PhotocraftApp, id: &str, params: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    if app.session.image_workspace_active() {
        let command = match id {
            "view.zoomIn" => Some(ViewCommands::ZoomIn),
            "view.zoomOut" => Some(ViewCommands::ZoomOut),
            "view.actualPixels" => Some(ViewCommands::ActualPixels),
            "view.twoHundredPercent" => Some(ViewCommands::TwoHundredPercent),
            "view.fitOnScreen" => Some(ViewCommands::FitOnScreen),
            "view.fillScreen" => Some(ViewCommands::FillScreen),
            _ => None,
        };
        if let Some(command) = command {
            let ppp = app.ctx().pixels_per_point();
            apply_zoom(&mut app.ui.image_workspace, command, ppp);
            app.ui.image_workspace.zoom = app.ui.image_workspace.view.device_zoom();
            return Some(Ok(json!({"zoom":app.ui.image_workspace.zoom})));
        }
    }
    if id == "workspace.image.enter" && app.ui.text_edit.as_ref().is_some_and(|edit| edit.mask) {
        return Some(Err(tl!("Finish the type mask before changing workspace.").into()));
    }
    if id == "workspace.image.enter" && app.dialog_open() {
        return Some(Err(tl!("Close the dialog before changing workspace.").into()));
    }
    if id != "workspace.image.download" || params.get("path").is_some() {
        return None;
    }
    Some(download(app))
}

fn download(app: &mut PhotocraftApp) -> Result<serde_json::Value, String> {
    let name = format!("image-edit-output-{}.png", chrono::Utc::now().timestamp_millis());
    let captured = app.session.image_workspace_document().cloned();
    let request =
        craft::host::PickRequest::save("image workspace").title(tl!("Download image")).file_name(name).suggested_extension("png").filter("PNG", &["png"]);
    app.ask_file(request, move |app, picked| {
        let path = match picked {
            craft::host::Picked::Saved { path, .. } => path,
            craft::host::Picked::Paths(paths) => paths.into_iter().next().ok_or("No PNG destination was selected.")?,
            _ => return Err("No PNG destination was selected.".into()),
        };
        let path = path.to_str().ok_or("The destination filename is not valid Unicode.")?.to_owned();
        let doc = captured.ok_or("No image in the image workspace.")?;
        let path = if std::path::Path::new(&path).extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("png")) {
            path
        } else {
            format!("{path}.png")
        };
        let settings = crate::services::ExportSettings::default();
        crate::app::ensure_memory_to_save(&doc, &path, &settings)?;
        let export = app.services.export.as_ref().ok_or("No exporter is available.")?;
        let (bytes, warnings) = export(&doc, &path, &settings)?;
        let write = app.services.write.as_mut().ok_or("No writer is available.")?;
        write(&path, &bytes)?;
        crate::notices::io_warnings(app, tl!("Exported image"), &warnings);
        Ok(json!({"path":path,"bytes":bytes.len(),"warnings":warnings}))
    })
}

const ZOOM_COMMANDS: [ViewCommands; 6] = [
    ViewCommands::ZoomIn,
    ViewCommands::ZoomOut,
    ViewCommands::ActualPixels,
    ViewCommands::TwoHundredPercent,
    ViewCommands::FitOnScreen,
    ViewCommands::FillScreen,
];
fn apply_zoom(state: &mut State, command: ViewCommands, ppp: f32) {
    state.capped_fit = false;
    let view = &mut state.view;
    match command {
        ViewCommands::TwoHundredPercent => {
            view.set_device_zoom(2.0);
        }
        ViewCommands::FillScreen => {
            let mut next = view.view();
            command.apply(&mut next, &view.target(), None, ppp, &ZoomScheme::PHOTOSHOP);
            *view = view.took(next);
        }
        _ => {
            view.apply(command);
        }
    }
}

/// A native document raster source: the display receives bounded requested regions and factors,
/// while the canonical composite keeps all underlying modes and sample depths.
struct Picture<'a> {
    doc: &'a photocraft_doc::Document,
    key: (u64, u64, usize),
    display: std::sync::Arc<photocraft_engine::display_color::CanvasDisplay>,
}
impl RasterSource for Picture<'_> {
    fn size(&self) -> PixelSize {
        PixelSize::new(self.doc.size.width, self.doc.size.height)
    }
    fn revision(&self) -> Revision {
        Revision::of(&(self.key, self.display.key, photocraft_raster::spill::read_error_generation()))
    }
    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }
    fn read(&self, region: PixelRect, factor: u32, out: &mut egui::ColorImage) {
        let rect = photocraft_geom::Rect::new(region.x0, region.y0, region.x1, region.y1);
        let buffer = photocraft_compose::render_reduced_by(self.doc, rect, factor.max(1));
        let pixels = self.display.to_rgba8(&buffer);
        let image = egui::ColorImage::from_rgba_unmultiplied([pixels.width as usize, pixels.height as usize], &pixels.pixels);
        out.pixels.fill(egui::Color32::TRANSPARENT);
        for (to, from) in out.pixels.iter_mut().zip(image.pixels) {
            *to = from;
        }
    }
}

/// The actual registered view scope, used only while this independent page is active.
pub(crate) fn command_root(app: &PhotocraftApp) -> egui::Id {
    app.ui.image_workspace.command_root.unwrap_or(egui::Id::NULL)
}

/// Apply the canonical policy before an app-only document dialog opens. Pure view/window
/// actions and field-local text shortcuts retain their own routes.
pub(crate) fn refusal(app: &PhotocraftApp, id: &str) -> Option<&'static str> {
    if !app.session.image_workspace_active() {
        return None;
    }
    let document_command = photocraft_engine::commands::find(id).is_some()
        || id.starts_with("edit.")
        || id.starts_with("select.")
        || matches!(
            id,
            "file.close"
                | "file.closeOthers"
                | "file.save"
                | "file.saveAs"
                | "file.saveACopy"
                | "file.revert"
                | "file.placeEmbedded"
                | "file.placeLinked"
                | "file.package"
                | "file.fileInfo"
                | "file.versionHistory"
                | "file.print"
                | "file.printOneCopy"
        );
    document_command.then(|| app.session.image_workspace_command_refusal(id)).flatten()
}

mod geometry {
    pub(super) fn fit_limit(width: u32, height: u32) -> f64 {
        (800.0 / f64::from(width.max(1))).min(600.0 / f64::from(height.max(1)))
    }

    pub(super) fn centered(width: u32, height: u32, ratio: f64) -> [f64; 4] {
        let (w, h) = (f64::from(width), f64::from(height));
        let (cw, ch) = (w.min(h * ratio), h.min(w / ratio));
        [(w - cw) * 0.5, (h - ch) * 0.5, cw, ch]
    }

    // Bound the edited side by both fields' limits before deriving the other.
    pub(super) fn constrain(width: f64, height: f64, ratio: f64, width_changed: bool) -> [f64; 2] {
        if width_changed {
            let w = width.clamp(ratio.max(1.0), (300000.0 * ratio).min(300000.0));
            [w, w / ratio]
        } else {
            let h = height.clamp((1.0 / ratio).max(1.0), (300000.0 / ratio).min(300000.0));
            [h * ratio, h]
        }
    }

    #[test]
    fn measured_fits_and_centered_crop() {
        assert_eq!(fit_limit(800, 600), 1.0);
        assert_eq!(fit_limit(400, 300), 2.0);
        assert_eq!(fit_limit(500, 400), 1.5);
        assert_eq!(centered(500, 400, 1.0), [50.0, 0.0, 400.0, 400.0]);
    }

    #[test]
    fn extreme_ratios_stay_valid_at_both_field_limits() {
        assert_eq!(constrain(8.0, 100000.0, 8.0, false), [300000.0, 37500.0]);
        assert_eq!(constrain(100000.0, 8.0, 0.125, true), [37500.0, 300000.0]);
        assert_eq!(constrain(1.0, 8.0, 8.0, true), [8.0, 1.0]);
        assert_eq!(constrain(8.0, 1.0, 0.125, false), [1.0, 8.0]);
    }
}
