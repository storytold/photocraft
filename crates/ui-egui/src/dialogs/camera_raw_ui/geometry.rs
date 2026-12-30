//! The crop tool always samples the whole upright image. Applying a crop replaces only the
//! preview source. Open and Save Images use the original sensor data and the same frame.

use super::crop_editor::CropEditor;
use super::{
    CameraRaw, DetailPreview, PcRawSource, PhotocraftApp, ProxyBase, ProxyJob, RawOpen, Rect, SourceInit, convert, filmstrip, framed_surface, hosted_mut, image,
};
use crate::dialogs::camera_raw_detail_ui::Coverage;
use craft::behavior::PixelSize;
use craft::imaging::ui::raw_develop::RawFraming;
use photocraft_io::{camera_raw_xmp::Crop, raw::RawGeometry};
use photocraft_raster::Surface;
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Copy, Default, PartialEq)]
struct Frame {
    geometry: RawGeometry,
    // XMP and the automation interface use the stored orientation.
    crop: Option<Crop>,
}

impl Frame {
    fn current(raw: &RawOpen) -> Self {
        Self { geometry: raw.geometry, crop: raw.crop }
    }

    fn set(self, raw: &mut RawOpen) {
        raw.geometry = self.geometry;
        raw.crop = self.crop;
    }

    fn upright(self, orientation: u16) -> Option<Crop> {
        self.crop.map(|rect| rect.oriented(orientation))
    }
}

struct Editing {
    editor: CropEditor,
    texture: egui::TextureHandle,
}

struct State {
    active: Frame,
    editing: Option<Editing>,
    pending: Option<(Frame, Change)>,
    undo: Vec<Frame>,
    redo: Vec<Frame>,
}

#[derive(Clone, Copy)]
enum Change {
    Apply,
    Undo,
    Redo,
}

impl State {
    fn target(&self) -> Frame {
        self.pending.map_or(self.active, |(frame, _)| frame)
    }

    fn edit(&mut self, next: Frame) {
        self.pending = (next != self.active).then_some((next, Change::Apply));
    }

    // Commit history only after the new preview exists. One request may set several fields.
    fn installed(&mut self, next: Frame, change: Change) {
        match change {
            Change::Apply => {
                self.undo.push(self.active);
                self.redo.clear();
            }
            Change::Undo => {
                self.undo.pop();
                self.redo.push(self.active);
            }
            Change::Redo => {
                self.redo.pop();
                self.undo.push(self.active);
            }
        }
        self.active = next;
    }
}

pub(super) struct Framing {
    original: Surface,
    bounds: Rect,
    orientation: u16,
    opening: Frame,
    proxy: ProxyBase,
    display: Arc<photocraft_engine::display_color::CanvasDisplay>,
    state: Mutex<State>,
}

impl Framing {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn reset_value(&self, to_open: bool) -> Frame {
        if to_open { self.opening } else { Frame::default() }
    }

    fn source(self: &Arc<Self>, current: &PcRawSource, frame: Frame) -> Result<PcRawSource, String> {
        let (surface, area) = framed_surface::frame(&self.original, self.bounds, frame.geometry, frame.upright(self.orientation))?;
        let (w, h) = (area.width() as usize, area.height() as usize);
        let (proxy, pw, ph, block) = convert::box_proxy(&surface, area, w, h);
        let mut next = PcRawSource::new(SourceInit {
            proxy,
            selection: None,
            gray: current.gray,
            proxy_size: (pw, ph),
            full_size: (w, h),
            block,
            float: current.float,
            display: current.display.clone(),
            gpu: current.gpu.clone(),
            encoding_gamma: current.inputs.encoding_gamma,
            lab_transform: current.lab_transform.clone(),
            scope_transform: current.scope_transform.clone(),
            detail: DetailPreview::new(surface, area, Coverage::None),
            ctx: current.ctx.clone(),
        });
        next.set_raw_curve(self.proxy.raw_curve.clone());
        next.framing = Some(self.clone());
        Ok(next)
    }
}

fn parse_crop(value: &Value) -> Result<Option<Crop>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let error = || "crop must contain left, top, right and bottom fractions in 0..1".to_owned();
    if value.as_object().is_none_or(|map| map.len() != 4) {
        return Err(error());
    }
    let edge = |name: &str| value[name].as_f64().filter(|n| (0.0..=1.0).contains(n)).map(|n| n as f32).ok_or_else(error);
    let crop = Crop { left: edge("left")?, top: edge("top")?, right: edge("right")?, bottom: edge("bottom")? };
    if crop.left >= crop.right || crop.top >= crop.bottom {
        return Err(error());
    }
    Ok(Some(crop))
}

impl RawFraming for Framing {
    fn toolbar(&self, ui: &mut egui::Ui, settings: &CameraRaw) {
        let mut state = self.state();
        let shortcut = |key| {
            !ui.ctx().text_edit_focused()
                && !egui::Popup::is_any_open(ui.ctx())
                && ui.input_mut(|i| i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, key))
        };
        let level_shortcut = shortcut(egui::Key::A);
        let crop_shortcut = shortcut(egui::Key::C);
        if (ui.button(tl!("Crop and rotate")).on_hover_text(tl!("Crop and rotate (C) or straighten (A)")).clicked() || crop_shortcut || level_shortcut)
            && state.editing.is_none()
        {
            let px = ProxyJob { base: self.proxy.clone(), params: settings.clone() }.run().px;
            let (w, h) = self.proxy.size;
            let texture = ui.ctx().load_texture("raw-framing", image(&px, w, h, &self.display), egui::TextureOptions::LINEAR);
            let size = [self.bounds.width() as usize, self.bounds.height() as usize];
            let editor = CropEditor::new(state.active.geometry, state.active.upright(self.orientation), size)
                .with_as_shot(self.opening.upright(self.orientation))
                .with_level(level_shortcut);
            state.editing = Some(Editing { editor, texture });
            ui.ctx().request_repaint();
        }
        if let Some(&previous) = state.undo.last()
            && ui.button(tl!("Undo crop")).clicked()
        {
            state.pending = Some((previous, Change::Undo));
        }
        if let Some(&next) = state.redo.last()
            && ui.button(tl!("Redo crop")).clicked()
        {
            state.pending = Some((next, Change::Redo));
        }
    }

    fn editing(&self) -> bool {
        self.state().editing.is_some()
    }

    fn editor(&self, ui: &mut egui::Ui) {
        let mut state = self.state();
        let Some(edit) = &mut state.editing else { return };
        if let Some(apply) = edit.editor.show(ui, edit.texture.id()) {
            if apply {
                let (geometry, upright) = edit.editor.value();
                let inverse = match self.orientation {
                    6 => 8,
                    8 => 6,
                    other => other,
                };
                let crop = if upright == state.active.upright(self.orientation) { state.active.crop } else { upright.map(|c| c.oriented(inverse)) };
                state.edit(Frame { geometry, crop });
            }
            state.editing = None;
            ui.ctx().request_repaint();
        }
    }

    fn cancel(&self) {
        self.state().editing = None;
    }

    fn fields(&self) -> Map<String, Value> {
        let state = self.state();
        let frame = state.target();
        let crop = frame.crop.map(|c| json!({"top": c.top, "left": c.left, "bottom": c.bottom, "right": c.right}));
        Map::from_iter([("crop".into(), json!(crop)), ("geometry".into(), json!(frame.geometry))])
    }

    fn set(&self, fields: &[(String, Value)]) -> Result<(), String> {
        let mut state = self.state();
        let mut next = state.target();
        for (key, value) in fields {
            match key.as_str() {
                "resetToOpen" | "resetToDefault" if value == true => next = self.reset_value(key == "resetToOpen"),
                "crop" => next.crop = parse_crop(value)?,
                "geometry" => {
                    next.geometry = serde_json::from_value(value.clone()).map_err(|e| format!("geometry: {e}"))?;
                    if !next.geometry.is_valid() {
                        return Err("geometry requires 0 to 3 turns and an angle from -45 to 45 degrees".into());
                    }
                }
                _ => {}
            }
        }
        if next != state.target() {
            state.edit(next);
        }
        Ok(())
    }

    fn can_reset(&self, to_open: bool) -> bool {
        self.state().active != self.reset_value(to_open)
    }

    fn reset(&self, to_open: bool) {
        self.state().edit(self.reset_value(to_open));
    }
}

/// Keep an uncropped proxy for the editor. An existing sidecar can already select a smaller area.
pub(super) fn attach(mut source: PcRawSource, original: Surface, bounds: Rect, raw: &RawOpen) -> Result<PcRawSource, String> {
    let active = Frame::current(raw);
    let tool = Arc::new(Framing {
        original,
        bounds,
        orientation: raw.orientation,
        opening: Frame { geometry: raw.read_geometry, crop: raw.read_crop },
        proxy: source.proxy_base(),
        display: source.display.clone(),
        state: Mutex::new(State { active, pending: None, editing: None, undo: Vec::new(), redo: Vec::new() }),
    });
    if active.crop.is_some() || !active.geometry.is_identity() {
        return tool.source(&source, active);
    }
    source.framing = Some(tool);
    Ok(source)
}

/// Install frame edits before processing a request to save, switch photos or open the document.
pub(super) fn take(app: &mut PhotocraftApp) -> Result<(), String> {
    let Some(session) = &mut app.raw else { return Ok(()) };
    let (Some(tool), Some(raw)) = (&session.source.framing, &mut session.raw_open) else { return Ok(()) };
    let pending = tool.state().pending.take();
    if let Some((frame, change)) = pending {
        frame.set(raw);
        install(app, change)?;
    }
    Ok(())
}

pub(super) fn refresh(app: &mut PhotocraftApp) -> Result<(), String> {
    install(app, Change::Apply)
}

fn install(app: &mut PhotocraftApp, change: Change) -> Result<(), String> {
    let Some(session) = &mut app.raw else { return Ok(()) };
    let (Some(tool), Some(raw)) = (&session.source.framing, &mut session.raw_open) else { return Ok(()) };
    let frame = Frame::current(raw);
    if frame == tool.state().active {
        return Ok(());
    }
    let source = match tool.source(&session.source, frame) {
        Ok(source) => Arc::new(source),
        Err(error) => {
            tool.state().active.set(raw);
            return Err(error);
        }
    };
    tool.state().installed(frame, change);
    session.source = source.clone();
    if let Some(hosted) = hosted_mut(app) {
        hosted.set_source(source.clone());
        hosted.workspace_mut().reframe(&source.ctx, PixelSize::new(source.full_w as u32, source.full_h as u32));
    }
    if app.raw_shelf.len() > 1 {
        filmstrip::keep_settings(app);
    }
    source.ctx.request_repaint();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reset_in_the_same_request_discards_the_pending_frame() {
        let active = Frame::default();
        let mut state = State { active, pending: None, editing: None, undo: Vec::new(), redo: Vec::new() };
        let mut next = active;
        next.geometry.turns = 1;
        state.edit(next);
        state.edit(active);
        assert!(state.pending.is_none());
        assert!(state.undo.is_empty());
        state.edit(next);
        next.geometry.flip_horizontal = true;
        state.edit(next);
        let (frame, change) = state.pending.take().unwrap();
        state.installed(frame, change);
        assert!(state.undo == [active]);
        assert!(state.active == next);
    }
}
