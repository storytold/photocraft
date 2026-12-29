//! Non-destructive framing for an open raw. Keep the crop on the upright photo while the
//! controls and the drag handles work in pixels of the turned and mirrored image.

use craft::behavior::geometry::{AspectHold, BoxPart, CropBox, crop};
use craft::behavior::kurbo::{Point, Rect, Size};
use egui::{Color32, CursorIcon, Key, Modifiers, Pos2, Rect as ScreenRect, TextureId, Ui, pos2, vec2};
use photocraft_io::{camera_raw_xmp::Crop, raw::RawGeometry};

#[derive(Clone, Copy)]
struct Drag {
    start: Point,
    frame: CropBox,
    part: BoxPart,
    angle: f32,
}

pub(super) struct CropEditor {
    size: [usize; 2],
    geometry: RawGeometry,
    crop: Option<Crop>,
    as_shot: Option<Crop>,
    ratio: [f64; 2],
    locked: bool,
    level: bool,
    grid: bool,
    drag: Option<Drag>,
}

impl CropEditor {
    pub(super) fn new(geometry: RawGeometry, crop: Option<Crop>, size: [usize; 2]) -> Self {
        let mut editor =
            Self { size: size.map(|n| n.max(1)), geometry, crop, as_shot: crop, ratio: [1.0; 2], locked: false, level: false, grid: true, drag: None };
        editor.use_current_ratio();
        editor
    }

    pub(super) fn with_as_shot(mut self, crop: Option<Crop>) -> Self {
        self.as_shot = crop;
        self
    }

    pub(super) fn with_level(mut self, level: bool) -> Self {
        self.level = level;
        self
    }

    pub(super) fn value(&self) -> (RawGeometry, Option<Crop>) {
        (self.geometry, self.crop)
    }

    fn bounds(&self) -> Rect {
        let (w, h) = self.geometry.size(self.size[0], self.size[1]);
        Rect::new(0.0, 0.0, w as f64, h as f64)
    }

    fn frame(&self) -> Rect {
        let bounds = self.bounds();
        let Some(crop) = self.crop else { return bounds };
        match crop.oriented(self.geometry.orientation()).pixels(bounds.width() as usize, bounds.height() as usize) {
            Some((x, y, right, bottom)) => Rect::new(x as f64, y as f64, right as f64, bottom as f64),
            None => bounds,
        }
    }

    fn set_frame(&mut self, rect: Rect) {
        let bounds = self.bounds();
        let Some(frame) = CropBox::upright(rect).kept_inside(bounds) else { return };
        let r = frame.rect;
        let edge = |a: f64, b: f64, size: f64| {
            // Round the extent once. Rounding both edges can add a pixel to a centered crop.
            let length = (b - a).round().clamp(1.0, size);
            let start = a.round().clamp(0.0, size - length);
            let end = start + length;
            ((start / size) as f32, (end / size) as f32)
        };
        let (left, right) = edge(r.x0, r.x1, bounds.width());
        let (top, bottom) = edge(r.y0, r.y1, bounds.height());
        let inverse = match self.geometry.orientation() {
            6 => 8,
            8 => 6,
            other => other,
        };
        self.crop = (left > 0.0 || right < 1.0 || top > 0.0 || bottom < 1.0).then(|| Crop { left, right, top, bottom }.oriented(inverse));
        if !self.locked {
            self.use_current_ratio();
        }
    }

    fn turn(&mut self, right: bool) {
        let g = &mut self.geometry;
        g.turns = (g.turns + if right { 1 } else { 3 }) % 4;
        // The flip axes follow the display. A quarter turn exchanges them.
        std::mem::swap(&mut g.flip_horizontal, &mut g.flip_vertical);
        self.ratio.swap(0, 1);
    }

    fn flip(&mut self, horizontal: bool) {
        let g = &mut self.geometry;
        if horizontal {
            g.flip_horizontal = !g.flip_horizontal;
        } else {
            g.flip_vertical = !g.flip_vertical;
        }
        g.angle = -g.angle;
    }

    fn use_current_ratio(&mut self) {
        let r = self.frame();
        let (mut a, mut b) = (r.width() as usize, r.height() as usize);
        while b > 0 {
            (a, b) = (b, a % b);
        }
        let divisor = (a as f64).max(r.width().max(r.height()) / 65_000.0);
        self.ratio = [r.width(), r.height()].map(|n| (n / divisor).max(0.001));
    }

    fn lock(&mut self) {
        self.locked = !self.locked;
        if self.locked {
            self.use_current_ratio();
        }
    }

    fn aspect(&self) -> f64 {
        self.ratio[0] / self.ratio[1]
    }

    fn fit_ratio(&mut self) {
        let b = self.bounds();
        let h = (b.width() / self.aspect()).min(b.height());
        self.locked = true;
        self.set_frame(Rect::from_center_size(b.center(), Size::new(h * self.aspect(), h)));
    }

    fn swap_ratio(&mut self) {
        if !self.locked {
            self.use_current_ratio();
        }
        self.ratio.swap(0, 1);
        self.fit_ratio();
    }

    fn preset(&mut self, w: f64, h: f64) {
        let b = self.bounds();
        self.ratio = if (b.width() < b.height()) == (w < h) { [w, h] } else { [h, w] };
        self.fit_ratio();
    }

    fn aspect_controls(&mut self, ui: &mut Ui) {
        ui.strong(tl!("Aspect ratio"));
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(self.as_shot.is_some(), egui::Button::new(tl!("As Shot"))).clicked() {
                self.crop = self.as_shot;
                self.locked = false;
                self.use_current_ratio();
            }
            if ui.button(tl!("Full")).clicked() {
                self.crop = None;
                self.locked = false;
                self.use_current_ratio();
            }
            if ui.button(tl!("Original")).clicked() {
                self.crop = None;
                self.use_current_ratio();
                self.locked = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (w, h) in [(1.0, 1.0), (4.0, 5.0), (8.5, 11.0), (5.0, 7.0), (2.0, 3.0), (4.0, 3.0), (16.0, 9.0), (16.0, 10.0)] {
                if ui.button(format!("{w} × {h}")).clicked() {
                    self.preset(w, h);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let mut changed = false;
            for (i, name) in [tl!("Ratio width"), tl!("Ratio height")].into_iter().enumerate() {
                if i == 1 {
                    ui.label("×");
                }
                let number = egui::DragValue::new(&mut self.ratio[i]).range(0.001..=65_000.0).speed(0.01).max_decimals(3).update_while_editing(false);
                changed |= ui.add(number).accessible_name(name).changed();
            }
            if changed {
                self.fit_ratio();
            }
            if ui.button(tl!("Swap")).on_hover_text(tl!("Swap width and height (X)")).clicked() {
                self.swap_ratio();
            }
        });
        ui.horizontal_wrapped(|ui| {
            let mut locked = self.locked;
            if ui.checkbox(&mut locked, tl!("Lock ratio")).on_hover_text(tl!("Lock aspect ratio (Alt+A)")).changed() {
                self.lock();
            }
            ui.checkbox(&mut self.grid, tl!("Show grid"));
        });
    }

    fn dimensions(&mut self, ui: &mut Ui) {
        let b = self.bounds();
        let r = self.frame();
        ui.strong(tl!("Crop bounds (pixels)"));
        let (mut x, mut y, mut w, mut h) = (r.x0, r.y0, r.width(), r.height());
        egui::Grid::new("raw_crop_bounds").num_columns(2).show(ui, |ui| {
            let mut field = |name: &str, n: &mut f64, min: f64, max: f64| {
                let id = ui.label(name).id;
                let changed = ui.add(egui::DragValue::new(n).range(min..=max).fixed_decimals(0).update_while_editing(false)).labelled_by(id).changed();
                ui.end_row();
                changed
            };
            let mut changed = field(tl!("Left"), &mut x, 0.0, b.width() - w);
            changed |= field(tl!("Top"), &mut y, 0.0, b.height() - h);
            let width = field(tl!("Width"), &mut w, 1.0, b.width());
            let height = field(tl!("Height"), &mut h, 1.0, b.height());
            if self.locked && width {
                h = w / self.aspect();
            } else if self.locked && height {
                w = h * self.aspect();
            }
            if changed || width || height {
                self.set_frame(Rect::new(x, y, x + w, y + h));
            }
        });
    }

    fn controls(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(7.0, 7.0);
        ui.heading(tl!("Crop and rotate"));
        ui.horizontal_wrapped(|ui| {
            if ui.button(tl!("Rotate left")).clicked() {
                self.turn(false);
            }
            if ui.button(tl!("Rotate right")).clicked() {
                self.turn(true);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button(tl!("Flip horizontal")).clicked() {
                self.flip(true);
            }
            if ui.button(tl!("Flip vertical")).clicked() {
                self.flip(false);
            }
        });
        ui.separator();
        let angle = ui
            .horizontal(|ui| {
                let id = ui.strong(tl!("Straighten")).id;
                if ui.small_button(tl!("Reset angle")).clicked() {
                    self.geometry.angle = 0.0;
                }
                id
            })
            .inner;
        ui.spacing_mut().slider_width = (ui.available_width() - 90.0).max(60.0);
        ui.add(egui::Slider::new(&mut self.geometry.angle, -45.0..=45.0).step_by(0.01).fixed_decimals(2).suffix("°")).labelled_by(angle);
        ui.toggle_value(&mut self.level, tl!("Draw a straight line")).on_hover_text(tl!("Straighten (A)"));
        if self.level {
            ui.label(tl!("Drag along a horizon or a vertical edge."));
        } else {
            ui.label(tl!("Drag the edges to crop. Drag inside to move the crop, or outside to rotate."));
        }
        ui.separator();
        self.aspect_controls(ui);
        ui.separator();
        self.dimensions(ui);
    }

    fn shortcuts(&mut self, ui: &Ui) -> bool {
        if ui.ctx().text_edit_focused() || egui::Popup::is_any_open(ui.ctx()) {
            return false;
        }
        // egui also matches Alt+A against plain A. Consume the more specific key first.
        if ui.input_mut(|i| i.consume_key(Modifiers::ALT, Key::A)) {
            self.lock();
        } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::A)) {
            self.level = true;
        } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::C)) {
            self.level = false;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::X)) {
            self.swap_ratio();
        }
        // A focused button keeps Enter. Otherwise accept either a native key or the
        // dialog host's routed Submit, as a normal dialog footer does.
        ui.ctx().memory(|m| m.focused()).is_none_or(|id| id == ui.scope_id().with("raw_crop_canvas"))
            && (ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) || craft::ui::runtime::keys::take_submit(ui.ctx()))
    }

    pub(super) fn show(&mut self, ui: &mut Ui, texture: TextureId) -> Option<bool> {
        // The dialog can give its scroll body a height of 32768 points. Keep the
        // image and footer in the visible area. Only the controls should scroll.
        let all = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        if !all.is_positive() || !all.is_finite() || ui.is_sizing_pass() {
            return None;
        }
        let mut result = self.shortcuts(ui).then_some(true);
        let (canvas, controls) = if all.width() < 520.0 { all.split_top_bottom_at_fraction(0.53) } else { all.split_left_right_at_x(all.right() - 296.0) };
        let panel = controls.shrink(10.0);
        let (body, footer) = panel.split_top_bottom_at_y((panel.bottom() - 38.0).max(panel.top()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
            egui::ScrollArea::vertical().id_salt("raw_crop_controls").show(ui, |ui| self.controls(ui));
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(footer).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
            if ui.add(egui::Button::new(tl!("Apply")).selected(true).min_size(vec2(75.0, 28.0))).clicked() {
                result = Some(true);
            }
            if ui.button(tl!("Cancel")).clicked() {
                result = Some(false);
            }
            if ui.button(tl!("Reset")).clicked() {
                *self = Self::new(RawGeometry::default(), None, self.size).with_as_shot(self.as_shot);
            }
        });
        self.canvas(ui, canvas, texture);
        result
    }

    fn drag_to(&mut self, drag: Drag, point: Point) {
        let ratio = self.locked.then(|| self.aspect());
        let delta = point - drag.start;
        let next = match drag.part {
            BoxPart::Outside => {
                let center = drag.frame.center();
                let sweep = crop::direction(center, point) - crop::direction(center, drag.start);
                self.set_angle(f64::from(drag.angle) + crop::normalized_angle(sweep.to_degrees()));
                return;
            }
            BoxPart::Inside if drag.frame.rect == self.bounds() => {
                // The full frame cannot move. An inside drag draws a new crop.
                CropBox::upright(Rect::from_points(drag.start, drag.start)).resized(
                    BoxPart::Corner(2),
                    delta,
                    ratio.map_or(AspectHold::Free, AspectHold::Ratio),
                    false,
                )
            }
            BoxPart::Inside => drag.frame.moved(delta),
            part => drag.frame.resized(part, delta, ratio.map_or(AspectHold::Free, AspectHold::Ratio), false),
        };
        if next.size_ok(1.0) {
            self.set_frame(next.rect);
        }
    }

    fn set_angle(&mut self, degrees: f64) {
        self.geometry.angle = ((degrees.clamp(-45.0, 45.0) * 100.0).round() / 100.0) as f32;
    }

    fn pointer(&mut self, response: &egui::Response, image: ScreenRect, scale: f32) -> Option<[Pos2; 2]> {
        let pos = response.interact_pointer_pos().or_else(|| response.hover_pos())?;
        let p = (pos - image.min) / scale;
        let point = Point::new(f64::from(p.x), f64::from(p.y));
        let frame = CropBox::upright(self.frame());
        let part = frame.part_at(point, f64::from(9.0 / scale));
        if response.drag_started_by(egui::PointerButton::Primary) {
            response.request_focus();
            self.drag = Some(Drag { start: point, frame, part, angle: self.geometry.angle });
        }
        let active = self.drag.map_or(part, |d| d.part);
        let cursor = match active {
            _ if self.level => CursorIcon::Crosshair,
            BoxPart::Corner(0 | 2) => CursorIcon::ResizeNwSe,
            BoxPart::Corner(_) => CursorIcon::ResizeNeSw,
            BoxPart::Edge(0 | 2) => CursorIcon::ResizeVertical,
            BoxPart::Edge(_) => CursorIcon::ResizeHorizontal,
            BoxPart::Inside if frame.rect != self.bounds() => CursorIcon::Move,
            BoxPart::Outside => CursorIcon::Grab,
            _ => CursorIcon::Crosshair,
        };
        response.clone().on_hover_and_drag_cursor(cursor);
        let drag = self.drag?;
        if response.drag_stopped() {
            self.drag = None;
            response.ctx.request_repaint();
        }
        if self.level {
            let start = image.min + vec2(drag.start.x as f32, drag.start.y as f32) * scale;
            if response.drag_stopped()
                && start.distance(pos) >= 5.0
                && let Some(degrees) = CropBox::level_angle(drag.start, point)
            {
                self.set_angle(f64::from(drag.angle) - degrees);
                self.level = false;
                return None;
            }
            return Some([start, pos]);
        }
        self.drag_to(drag, point);
        None
    }

    fn canvas(&mut self, ui: &mut Ui, canvas: ScreenRect, texture: TextureId) {
        let bounds = self.bounds();
        let size = vec2(bounds.width() as f32, bounds.height() as f32);
        let scale = (canvas.shrink(22.0).size() / size).min_elem();
        if scale <= 0.0 {
            return;
        }
        let image = ScreenRect::from_center_size(canvas.center(), size * scale);
        let response = ui.interact(canvas, ui.scope_id().with("raw_crop_canvas"), egui::Sense::drag());
        let line = self.pointer(&response, image, scale);
        if !response.dragged() {
            self.drag = None;
        }
        let r = self.frame();
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{} · {} × {} px", tl!("Crop preview"), r.width(), r.height())));
        let painter = ui.painter_at(canvas);
        painter.rect_filled(canvas, 0, Color32::from_gray(32));
        let mapping = self.geometry.mapping(self.size[0], self.size[1]);
        let mut mesh = egui::Mesh::with_texture(texture);
        mesh.add_rect_with_uv(image, ScreenRect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        // The mapping is affine, so the four edge samples give the same transform as Open.
        for vertex in &mut mesh.vertices {
            let [x, y] = mapping.source(vertex.uv.x * size.x - 0.5, vertex.uv.y * size.y - 0.5);
            vertex.uv = pos2((x + 0.5) / self.size[0] as f32, (y + 0.5) / self.size[1] as f32);
        }
        painter.add(mesh);
        let to_screen = |x: f64, y: f64| image.min + vec2(x as f32, y as f32) * scale;
        let frame = ScreenRect::from_min_max(to_screen(r.x0, r.y0), to_screen(r.x1, r.y1));
        paint_frame(&painter, image, frame, self.grid);
        if let Some(line) = line {
            painter.line_segment(line, (4.0, Color32::BLACK));
            painter.line_segment(line, (2.0, Color32::WHITE));
        }
    }
}

fn paint_frame(p: &egui::Painter, image: ScreenRect, r: ScreenRect, grid: bool) {
    let (top, lower) = image.split_top_bottom_at_y(r.top());
    let (mid, bottom) = lower.split_top_bottom_at_y(r.bottom());
    let (left, _) = mid.split_left_right_at_x(r.left());
    let (_, right) = mid.split_left_right_at_x(r.right());
    for rect in [top, bottom, left, right] {
        p.rect_filled(rect, 0, Color32::from_black_alpha(148));
    }
    if grid && r.size().min_elem() > 30.0 {
        for t in [1.0 / 3.0, 2.0 / 3.0] {
            for (width, color) in [(2.0, Color32::from_black_alpha(85)), (1.0, Color32::from_white_alpha(190))] {
                p.line_segment([r.lerp_inside([t, 0.0]), r.lerp_inside([t, 1.0])], (width, color));
                p.line_segment([r.lerp_inside([0.0, t]), r.lerp_inside([1.0, t])], (width, color));
            }
        }
    }
    p.rect_stroke(r, 0, (3.0, Color32::from_black_alpha(160)), egui::StrokeKind::Middle);
    p.rect_stroke(r, 0, (1.0, Color32::WHITE), egui::StrokeKind::Middle);
    for center in [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.center_top(), r.right_center(), r.center_bottom(), r.left_center()] {
        let handle = ScreenRect::from_center_size(center, vec2(8.0, 8.0));
        p.rect_filled(handle, 1, Color32::WHITE);
        p.rect_stroke(handle, 1, (1.0, Color32::BLACK), egui::StrokeKind::Outside);
    }
}

#[cfg(test)]
mod tests {
    use super::{BoxPart, Crop, CropBox, CropEditor, Drag, Key, Modifiers, Point, RawGeometry, Rect, TextureId};

    #[test]
    fn a_preset_fills_the_longest_possible_centered_rectangle() {
        let mut editor = CropEditor::new(Default::default(), None, [2400, 1600]);
        for (w, h, expected) in [(1., 1., (1600., 1600.)), (4., 5., (2000., 1600.)), (4., 3., (2133., 1600.)), (16., 9., (2400., 1350.))] {
            editor.preset(w, h);
            let frame = editor.frame();
            assert_eq!((frame.width(), frame.height()), expected);
            assert!((frame.center() - editor.bounds().center()).hypot() <= 0.5);
        }
        editor.turn(false);
        assert_eq!(editor.frame().height(), 2400.0);
        editor.swap_ratio();
        assert_eq!(editor.frame().width(), 1600.0);
        assert!(editor.frame().height() < editor.frame().width());
    }

    #[test]
    fn turn_and_mirror_follow_the_same_crop_and_reverse_the_correction_only_on_mirror() {
        let crop = Crop { left: 0.1, top: 0.2, right: 0.4, bottom: 0.8 };
        let mut editor = CropEditor::new(RawGeometry { angle: 4.5, ..Default::default() }, Some(crop), [2000, 1000]);
        editor.flip(true);
        assert_eq!(editor.value().0.angle, -4.5);
        let flipped = editor.frame();
        editor.turn(true);
        assert_eq!(editor.value().0.angle, -4.5);
        assert_eq!(editor.frame(), Rect::new(1000.0 - flipped.y1, flipped.x0, 1000.0 - flipped.y0, flipped.x1));
        editor.flip(false);
        assert_eq!(editor.frame(), Rect::new(200., 200., 800., 800.));
        editor.turn(false);
        assert_eq!(editor.value(), (RawGeometry { angle: 4.5, ..Default::default() }, Some(crop)));
    }

    #[test]
    fn a_handle_drag_survives_every_orientation_and_keeps_the_opposite_corner() {
        for turns in 0..4 {
            for flip_horizontal in [false, true] {
                let mut editor = CropEditor::new(RawGeometry { turns, flip_horizontal, ..Default::default() }, None, [1800, 1200]);
                let frame = CropBox::upright(editor.bounds());
                let drag = Drag { start: frame.corners()[0], frame, part: BoxPart::Corner(0), angle: 0.0 };
                editor.drag_to(drag, Point::new(217.0, 98.0));
                assert_eq!(editor.frame().origin(), Point::new(217.0, 98.0));
                assert_eq!(editor.frame().x1, frame.rect.x1);
                assert_eq!(editor.frame().y1, frame.rect.y1);
                let (geometry, crop) = editor.value();
                let reopened = CropEditor::new(geometry, crop, editor.size);
                assert_eq!(reopened.frame(), editor.frame());
            }
        }
    }

    #[test]
    fn aspect_shortcuts_change_the_displayed_crop() {
        let ctx = egui::Context::default();
        let mut editor = CropEditor::new(Default::default(), None, [2400, 1600]);
        let mut key = |key, modifiers| {
            let events = vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
            let input = egui::RawInput { events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                editor.show(ui, TextureId::default());
            })
            .textures_delta
            .clear();
            (editor.locked, editor.level, editor.frame())
        };
        let (locked, level, frame) = key(Key::A, Modifiers::ALT);
        assert!(locked && !level && frame.width() > frame.height());
        let (locked, level, frame) = key(Key::X, Modifiers::NONE);
        assert!(locked && !level && frame.width() < frame.height());
        assert!(key(Key::A, Modifiers::NONE).1);
        assert!(!key(Key::C, Modifiers::NONE).1);
    }

    #[test]
    fn drawing_a_horizon_corrects_the_slope_and_keeps_the_crop() {
        use egui::{Event, PointerButton, pos2, vec2};
        let ctx = egui::Context::default();
        let mut editor = CropEditor::new(Default::default(), None, [2400, 1600]);
        editor.preset(1., 1.);
        let crop = editor.value().1;
        editor.level = true;
        let screen_rect = Some(egui::Rect::from_min_size(Default::default(), vec2(1000., 700.)));
        let (a, b) = (pos2(250., 300.), pos2(450., 320.));
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for events in [vec![Event::PointerMoved(a)], vec![button(a, true)], vec![Event::PointerMoved(b)], vec![button(b, false)]] {
            ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                editor.show(ui, TextureId::default());
            })
            .textures_delta
            .clear();
        }
        assert!(!editor.level);
        assert_eq!(editor.value().1, crop);
        assert!((editor.geometry.angle + 0.1_f32.atan().to_degrees()).abs() < 0.01);
    }
}
