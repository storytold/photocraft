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
            frame_undo: Vec::new(),
            frame_redo: Vec::new(),
            gesture_before: None,
            image_key: None,
            view: FullWindowView::new(),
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
    edit_bar(app, ui);
    frame_fields(app, ui, &doc);
    frame_options(app, ui, &doc);
    zoom_bar(app, ui);
    let versions = app.session.image_workspace_versions().to_vec();
    canvas(app, ui, &doc, key, versions.len() > 1);
    version_strip(app, ui, &versions);
}

fn header(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let _ = Row::new().show(ui, |ui, _| {
        if Button::new(tl!("Return to document")).enabled(!app.session.image_workspace_publishing()).show(ui).clicked() {
            run(app, "workspace.image.leave", json!({}));
        }
        ui.heading(tl!("Image workspace"));
        ui.add_enabled_ui(app.session.image_workspace_document().is_some(), |ui| {
            if Button::new(tl!("Download PNG")).show(ui).clicked() {
                let ctx = ui.ctx().clone();
                if let Err(error) = crate::menus::invoke(app, &ctx, "workspace.image.download", json!({})) {
                    crate::notices::error(app, error);
                }
            }
        });
        if Button::new(tl!("Edit new")).enabled(!app.session.image_workspace_publishing()).show(ui).clicked() && run(app, "workspace.image.leave", json!({})) {
            if app.session.image_workspace_publishing() {
                app.ui.image_workspace.pending_home = app.session.image_workspace_publication_receipt();
            } else if !app.session.image_workspace_active() {
                app.ui.chrome.reveal_home(app.session.documents().len());
            }
        }
    });
}

fn edit_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let _ = Row::new().show(ui, |ui, _| {
        for (label, id, params) in [
            (tl!("Undo"), "workspace.image.undo", json!({})),
            (tl!("Redo"), "workspace.image.redo", json!({})),
            (tl!("Turn left"), "workspace.image.rotate", json!({"direction":"left"})),
            (tl!("Turn right"), "workspace.image.rotate", json!({"direction":"right"})),
            (tl!("Flip horizontally"), "workspace.image.flip", json!({"axis":"horizontal"})),
            (tl!("Flip vertically"), "workspace.image.flip", json!({"axis":"vertical"})),
        ] {
            let pending = match id {
                "workspace.image.undo" => !app.ui.image_workspace.frame_undo.is_empty(),
                "workspace.image.redo" => !app.ui.image_workspace.frame_redo.is_empty(),
                _ => false,
            };
            ui.add_enabled_ui(pending || app.session.is_enabled(id), |ui| {
                if Button::new(label).show(ui).clicked() {
                    let handled = match id {
                        "workspace.image.undo" => app.ui.image_workspace.undo_frame(),
                        "workspace.image.redo" => app.ui.image_workspace.redo_frame(),
                        _ => false,
                    };
                    if !handled {
                        run(app, id, params.clone());
                    }
                }
            });
        }
    });
}

fn frame_fields(app: &mut PhotocraftApp, ui: &mut egui::Ui, doc: &photocraft_doc::Document) {
    let before_fields = app.ui.image_workspace.frame();
    let _ = Row::new().show(ui, |ui, _| {
        for (label, index, range) in [
            (tl!("Left"), 0, -300000.0..=300000.0),
            (tl!("Top"), 1, -300000.0..=300000.0),
            (tl!("Width"), 2, 1.0..=300000.0),
            (tl!("Height"), 3, 1.0..=300000.0),
        ] {
            number(ui, label, &mut app.ui.image_workspace.crop[index], range);
        }
        if let Some((_, ratio)) = RATIOS.get(app.ui.image_workspace.ratio).filter(|(_, ratio)| *ratio > 0.0) {
            if app.ui.image_workspace.crop[2] != before_fields.crop[2] {
                app.ui.image_workspace.crop[3] = (app.ui.image_workspace.crop[2] / ratio).clamp(1.0, 300000.0);
            } else if app.ui.image_workspace.crop[3] != before_fields.crop[3] {
                app.ui.image_workspace.crop[2] = (app.ui.image_workspace.crop[3] * ratio).clamp(1.0, 300000.0);
            }
        }
        if Button::new(tl!("Swap dimensions")).show(ui).clicked() {
            let [x, y, w, h] = app.ui.image_workspace.crop;
            app.ui.image_workspace.crop = [x + (w - h) * 0.5, y + (h - w) * 0.5, h, w];
            app.ui.image_workspace.ratio = RATIOS.iter().position(|(_, ratio)| (*ratio - h / w).abs() < f64::EPSILON * 8.0).unwrap_or(0);
        }
        number(ui, tl!("Angle"), &mut app.ui.image_workspace.angle, -180.0..=180.0);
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
        let entries: Vec<_> = RATIOS.iter().enumerate().map(|(index, (label, _))| Entry::new(index, tl!(label).to_owned())).collect();
        if let Some(index) = Select::new(tl!("Aspect ratio"), Bind::given(app.ui.image_workspace.ratio), &entries).show(ui).events.committed().copied()
            && let Some((_, ratio)) = RATIOS.get(index)
        {
            app.ui.image_workspace.ratio = index;
            if *ratio > 0.0 {
                let w = f64::from(doc.size.width);
                let h = f64::from(doc.size.height);
                let cw = w.min(h * ratio);
                let ch = h.min(w / ratio);
                app.ui.image_workspace.crop = [(w - cw) * 0.5, (h - ch) * 0.5, cw, ch];
            }
        }
        if Button::new(tl!("Fit")).show(ui).clicked() {
            app.ui.image_workspace.view.apply(ViewCommands::FitOnScreen);
        }
        if Button::new("100%").show(ui).clicked() {
            app.ui.image_workspace.view.apply(ViewCommands::ActualPixels);
        }
        if Button::new(tl!("Straighten")).show(ui).clicked() {
            app.ui.image_workspace.straighten = true;
        }
        ui.label(if app.ui.image_workspace.straighten { tl!("Drag along an edge to straighten it.") } else { tl!("Drag a frame handle to crop or expand.") });
    });
    app.ui.image_workspace.remember_frame(before_ratio);
}

fn zoom_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let _ = Row::new().show(ui, |ui, cx| {
        while let Some((command, _)) = cx.take_command::<ViewCommands>() {
            apply_zoom(&mut app.ui.image_workspace.view, command, ui.pixels_per_point());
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
            apply_zoom(&mut app.ui.image_workspace.view, *command, ui.pixels_per_point());
        }
    });
}

fn canvas(app: &mut PhotocraftApp, ui: &mut egui::Ui, doc: &photocraft_doc::Document, key: (u64, u64, usize), has_versions: bool) {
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
    let mut canvas = FullWindowCanvas::new(Bind::bound(&mut state.view), &source).controls(|ui, at| {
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
    let strip_height = if has_versions { ui.spacing().interact_size.y + 64.0 + ui.spacing().item_spacing.y * 2.0 } else { 0.0 };
    let room = ui.available_size();
    ui.allocate_ui(egui::vec2(room.x, (room.y - strip_height).max(1.0)), |ui| {
        canvas.show(ui);
    });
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
        state.crop = [0.0, 0.0, f64::from(doc.size.width), f64::from(doc.size.height)];
        state.angle = 0.0;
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
    if versions.len() > 1 {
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
                        Some(cached) if cached.key == key => cached,
                        _ => {
                            let buffer = photocraft_compose::thumbnail_buffer(version, 64);
                            let pixels = display.to_rgba8(&buffer);
                            let image = egui::ColorImage::from_rgba_unmultiplied([pixels.width as usize, pixels.height as usize], &pixels.pixels);
                            let value = Preview { key, image: ui.ctx().load_texture("workspace-version-preview", image, egui::TextureOptions::LINEAR) };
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
    if !matches!(id, "file.closeAll" | "file.exit") || !app.session.image_workspace_active() || !app.session.image_workspace_dirty() {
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
            apply_zoom(&mut app.ui.image_workspace.view, command, ppp);
            app.ui.image_workspace.zoom = app.ui.image_workspace.view.device_zoom();
            return Some(Ok(json!({"zoom":app.ui.image_workspace.zoom})));
        }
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
        crate::app::ensure_memory_to_save(&doc, &path)?;
        let export = app.services.export.as_ref().ok_or("No exporter is available.")?;
        let (bytes, warnings) = export(&doc, &path, &crate::services::ExportSettings::default())?;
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
fn apply_zoom(view: &mut FullWindowView, command: ViewCommands, ppp: f32) {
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
