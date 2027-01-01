//! Shear's curve grid (#31924): a square of 4 x 4 cells with the curve that bends the rows, from the top row to the
//! bottom one. The grid counts -64 to 63 across (0 in the middle) and 1 (top) to 128 (bottom), as the reference dialog
//! and recorded actions do (`steps_distort.rs` converts the same units). The row keeps the curve in the command's own
//! `points` notation, `[t 0..1 from top to bottom, offset in half-heights]`, so OK, the preview, a smart filter and
//! `ui.dialog.set` all pass it to the engine as it is. The line drawn is the filter's own curve ([`ShearCurve`]).
//!
//! The mouse: a click on the grid adds a point, and a drag moves it. The two end points move only sideways; a point
//! between them moves both ways, stays between its neighbours, and goes when it is dragged out of the grid and let go.
//! The keyboard: Tab chooses a point, the arrows move it (with Shift eight steps), Insert or + adds one halfway to the
//! next, and Delete or Backspace removes one between the ends.

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use egui::{Color32, Key, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, pos2};
use photocraft_algo::ShearCurve;
use serde_json::{Map, Value, json};

/// Shear's command.
pub(crate) const COMMAND: &str = "filter.distort.shear";
/// The field and command parameter the curve is kept under.
pub(crate) const KEY: &str = "points";
/// The command's one bend, which seeds the curve until it is edited.
const AMOUNT: &str = "amount";
/// The most points a curve takes, as recorded actions do.
pub(crate) const MAX_POINTS: usize = 4096;
/// The grid's units across: the left edge and the right one.
pub(crate) const LEFT: f64 = -64.0;
pub(crate) const RIGHT: f64 = 63.0;
/// The grid's units down: the top row and the bottom one.
pub(crate) const TOP: f64 = 1.0;
pub(crate) const BOTTOM: f64 = 128.0;
/// The grid's side in points: one point for each unit.
const SIDE: f32 = 128.0;
/// Half the side of a point's square, and how far from its centre a press takes the point.
const HANDLE: f32 = 3.5;
const GRAB: f32 = 5.0;
/// A point between the ends goes when it is let go more than this many pixels outside the grid (measured: 3 px out is
/// enough, 2 px inside stays).
const REMOVE_OUTSIDE_PX: f32 = 2.0;
/// How far Shift with an arrow moves a point.
const BIG_STEP: f64 = 8.0;

/// A grid position `[x, y]` as the command's `[t, offset]`.
pub(crate) fn to_native(p: [f64; 2]) -> [f64; 2] {
    [(p[1] - TOP) / (BOTTOM - TOP), p[0] / 64.0]
}

/// The command's `[t, offset]` as a grid position `[x, y]`.
pub(crate) fn to_grid(p: [f64; 2]) -> [f64; 2] {
    [p[1] * 64.0, p[0] * (BOTTOM - TOP) + TOP]
}

/// The readable entries of the curve in `fields`, as the engine reads `points`; `None` when it has none.
fn listed_points(fields: &DialogFields) -> Option<Vec<[f32; 2]>> {
    let Some(FieldValue::Json(Value::Array(list))) = fields.get(KEY) else { return None };
    let listed: Vec<[f32; 2]> = list.iter().filter_map(|p| serde_json::from_value(p.clone()).ok()).collect();
    (!listed.is_empty()).then_some(listed)
}

/// Amount's bend as the command's points: the middle row moved by Amount, in percent of half the height.
fn amount_points(fields: &DialogFields) -> Vec<[f32; 2]> {
    let amount = fields.number(AMOUNT).filter(|a| a.is_finite()).unwrap_or(0.0).clamp(-100.0, 100.0) / 100.0;
    vec![[0.0, 0.0], [0.5, amount as f32], [1.0, 0.0]]
}

/// The points the filter runs with for `fields`, as the engine reads them: the readable entries of `points`, or else
/// the one bend of Amount.
pub(crate) fn engine_points(fields: &DialogFields) -> Vec<[f32; 2]> {
    listed_points(fields).unwrap_or_else(|| amount_points(fields))
}

/// A curve in grid units, sorted from top to bottom, with an end point on the top row and one on the bottom row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Curve {
    points: Vec<[f64; 2]>,
}

impl Curve {
    /// The curve the dialog shows for `fields`: the filter's points, with an end point added at the top or bottom where
    /// the list has none (the filter keeps the last offset past its points, so the line is the same).
    pub(crate) fn of(fields: &DialogFields) -> Self {
        if let Some(points) = listed_points(fields) {
            return Self::from_native(&points);
        }
        // Amount 0 is the straight line in the middle, with its two end points.
        let points = amount_points(fields);
        if points.iter().all(|p| p[1] == 0.0) {
            return Self { points: vec![[0.0, TOP], [0.0, BOTTOM]] };
        }
        Self::from_native(&points)
    }

    /// The curve through the command's `points`.
    pub(crate) fn from_native(points: &[[f32; 2]]) -> Self {
        let finite: Vec<[f32; 2]> = points.iter().copied().filter(|p| p.iter().all(|v| v.is_finite())).collect();
        let kept = ShearCurve::new(&finite);
        let mut points: Vec<[f64; 2]> = kept.points().iter().take(MAX_POINTS).map(|p| to_grid([f64::from(p[0]), f64::from(p[1])])).collect();
        match (points.first().copied(), points.last().copied()) {
            (Some(first), Some(last)) => {
                if first[1] > TOP {
                    points.insert(0, [first[0], TOP]);
                }
                if last[1] < BOTTOM {
                    points.push([last[0], BOTTOM]);
                }
            }
            _ => points = vec![[0.0, TOP], [0.0, BOTTOM]],
        }
        if points.len() > MAX_POINTS
            && let Some(last) = points.last().copied()
        {
            points.truncate(MAX_POINTS - 1);
            points.push(last);
        }
        Self { points }
    }

    pub(crate) fn points(&self) -> &[[f64; 2]] {
        &self.points
    }

    /// The curve as the `points` the command takes.
    pub(crate) fn native(&self) -> Value {
        Value::Array(self.points.iter().map(|p| json!(to_native(*p))).collect())
    }

    /// Whether the point `i` is one of the two ends.
    pub(crate) fn is_end(&self, i: usize) -> bool {
        i == 0 || i >= self.points.len().saturating_sub(1)
    }

    /// Every point on whole units inside the grid, as the dialog stores them: the ends on the top and bottom rows, and
    /// of the points between that land on the same row (or an end's row) only the first kept.
    /// Gives where each point went: its new index, or `None` when it was dropped.
    fn snap(&mut self) -> Vec<Option<usize>> {
        let last = self.points.len().saturating_sub(1);
        let mut snapped: Vec<[f64; 2]> = Vec::with_capacity(self.points.len());
        let mut moved = Vec::with_capacity(self.points.len());
        for (i, p) in self.points.iter().enumerate() {
            let x = p[0].round().clamp(LEFT, RIGHT);
            let y = match i {
                0 => TOP,
                _ if i == last => BOTTOM,
                _ => p[1].round().clamp(TOP, BOTTOM),
            };
            let taken = snapped.last().is_some_and(|before: &[f64; 2]| y <= before[1]) || (i != last && y >= BOTTOM);
            if taken {
                moved.push(None);
            } else {
                moved.push(Some(snapped.len()));
                snapped.push([x, y]);
            }
        }
        self.points = snapped;
        moved
    }

    /// Adds a point at the grid position `at`, or takes the point already on that row; gives its index.
    pub(crate) fn add(&mut self, at: [f64; 2]) -> usize {
        self.snap();
        if !at.iter().all(|v| v.is_finite()) {
            return 0;
        }
        let y = at[1].round().clamp(TOP, BOTTOM);
        if let Some(i) = self.points.iter().position(|p| p[1] == y) {
            return i;
        }
        let i = self.points.iter().position(|p| p[1] > y).unwrap_or(self.points.len());
        if self.points.len() >= MAX_POINTS || i == 0 {
            return i.saturating_sub(1);
        }
        self.points.insert(i, [at[0].round().clamp(LEFT, RIGHT), y]);
        i
    }

    /// Adds a point halfway between the point `i` and the next one (the one before, for the last point), when a whole
    /// row lies between them; gives its index.
    pub(crate) fn add_beside(&mut self, i: usize) -> Option<usize> {
        let i = (*self.snap().get(i)?)?;
        let (a, b) = if i + 1 < self.points.len() { (i, i + 1) } else { (i.checked_sub(1)?, i) };
        let (from, to) = (*self.points.get(a)?, *self.points.get(b)?);
        if to[1] - from[1] < 2.0 || self.points.len() >= MAX_POINTS {
            return None;
        }
        let y = ((from[1] + to[1]) / 2.0).floor();
        let curve = ShearCurve::new(&self.native_f32());
        let x = curve.at(to_native([0.0, y])[0]) * 64.0;
        self.points.insert(b, [x.round().clamp(LEFT, RIGHT), y]);
        Some(b)
    }

    fn native_f32(&self) -> Vec<[f32; 2]> {
        self.points.iter().map(|p| to_native(*p)).map(|p| [p[0] as f32, p[1] as f32]).collect()
    }

    /// Moves the point `i` towards the grid position `at`: an end only sideways, a point between both ways but not onto
    /// or past its neighbours' rows; always inside the grid.
    /// Gives the point's index after the move, `None` when there is no such point.
    pub(crate) fn move_to(&mut self, i: usize, at: [f64; 2]) -> Option<usize> {
        let i = (*self.snap().get(i)?)?;
        if !at.iter().all(|v| v.is_finite()) {
            return Some(i);
        }
        let end = self.is_end(i);
        let (above, below) = (i.checked_sub(1).and_then(|j| self.points.get(j)).map(|p| p[1]), i.checked_add(1).and_then(|j| self.points.get(j)).map(|p| p[1]));
        let p = self.points.get_mut(i)?;
        p[0] = at[0].round().clamp(LEFT, RIGHT);
        if !end && let (Some(above), Some(below)) = (above, below) {
            p[1] = at[1].round().clamp(above + 1.0, below - 1.0);
        }
        Some(i)
    }

    /// Removes the point `i` when it lies between the ends.
    pub(crate) fn remove(&mut self, i: usize) -> bool {
        if self.is_end(i) || i >= self.points.len() {
            return false;
        }
        self.points.remove(i);
        true
    }
}

/// `ui.dialog.set` of the curve: `null` goes back to the bend of Amount, and a list of `[t, offset]` points is kept as
/// given. Anything else is refused. Amount, which has no row of its own in the dialog, is set here too: its bend
/// replaces the curve, as in a script that passes Amount alone.
fn set_points(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    if key == AMOUNT {
        let amount = value.as_f64().filter(|a| (-100.0..=100.0).contains(a)).ok_or_else(|| format!("{AMOUNT} is a number from -100 to 100"))?;
        fields.set(AMOUNT, FieldValue::Number(amount.round()));
        fields.remove(KEY);
        return Ok(());
    }
    if value.is_null() {
        fields.remove(key);
        return Ok(());
    }
    let Some(list) = value.as_array() else { return Err(format!("{key} is a list of [t, offset] points")) };
    if list.is_empty() || list.len() > MAX_POINTS {
        return Err(format!("{key} takes 1 to {MAX_POINTS} points"));
    }
    if list.iter().any(|p| serde_json::from_value::<[f64; 2]>(p.clone()).is_err()) {
        return Err(format!("each entry of {key} is [t, offset]"));
    }
    fields.set(key, FieldValue::Json(value));
    Ok(())
}

/// The grid row. It reads Amount for the curve until the curve is edited, and writes `points` from then on.
pub(crate) fn row() -> Param {
    Param::custom(KEY, Label::from(tl!("Curve")), |ui, fields, _| show(ui, fields)).companions([AMOUNT]).on_set(set_points)
}

/// What the grid keeps between frames: the point a drag moves and the one to focus.
#[derive(Clone, Copy, Debug, Default)]
struct Held {
    dragging: Option<usize>,
    focus: Option<usize>,
}

/// The screen position of the grid position `p` in `rect`: each unit is a cell, and a point sits in its middle.
fn screen(rect: Rect, p: [f64; 2]) -> Pos2 {
    let cell = rect.width() / SIDE;
    pos2(rect.left() + ((p[0] - LEFT) as f32 + 0.5) * cell, rect.top() + ((p[1] - TOP) as f32 + 0.5) * cell)
}

/// The grid position under the screen position `at`, not limited to the grid.
fn grid(rect: Rect, at: Pos2) -> [f64; 2] {
    let cell = (rect.width() / SIDE).max(f32::EPSILON);
    [f64::from((at.x - rect.left()) / cell - 0.5) + LEFT, f64::from((at.y - rect.top()) / cell - 0.5) + TOP]
}

/// How many pixels `at` lies outside `rect` (0 inside it).
fn outside_px(ui: &egui::Ui, rect: Rect, at: Pos2) -> f32 {
    let dx = (rect.left() - at.x).max(at.x - rect.right()).max(0.0);
    let dy = (rect.top() - at.y).max(at.y - rect.bottom()).max(0.0);
    dx.max(dy) * ui.ctx().pixels_per_point()
}

/// The name of the point `i` in the accessibility tree.
pub(crate) fn point_name(i: usize) -> String {
    crate::i18n::fmt(tl!("Curve point {n}"), &[("n", &(i + 1).to_string())])
}

/// The position of `p` as the accessibility tree reads it.
pub(crate) fn point_value(p: [f64; 2]) -> String {
    format!("{}, {}", p[0].round(), p[1].round())
}

fn show(ui: &mut egui::Ui, fields: &mut DialogFields) -> egui::Response {
    let t = crate::theme::Tokens::get(ui.ctx());
    let mut curve = Curve::of(fields);
    // A margin around the grid keeps the squares of points on its edges whole.
    let (outer, _) = ui.allocate_exact_size(Vec2::splat(SIDE + 2.0 * (HANDLE + 1.0)), Sense::hover());
    let rect = outer.shrink(HANDLE + 1.0);
    let grid_response = ui.interact(rect, ui.scope_id().with("shear curve grid"), Sense::click_and_drag());
    let id = grid_response.id;
    let mut held = ui.data(|d| d.get_temp::<Held>(id)).unwrap_or_default();
    let mut edited = false;
    let pointer = ui.input(|i| i.pointer.interact_pos());

    // A press on the grid, away from the points, adds one there; a drag then moves it.
    let started = grid_response.drag_started_by(PointerButton::Primary);
    if grid_response.clicked_by(PointerButton::Primary) || started {
        let at = if started { ui.input(|i| i.pointer.press_origin()) } else { pointer };
        if let Some(at) = at.filter(|at| rect.contains(*at)) {
            let i = curve.add(grid(rect, at));
            held.focus = Some(i);
            held.dragging = started.then_some(i);
            edited = true;
        }
    }

    let painter = ui.painter_at(outer);
    painter.rect_filled(rect, 0.0, t.field);
    for k in 1..4 {
        let at = k as f32 * rect.width() / 4.0;
        let line = Stroke::new(1.0, t.separator);
        painter.line_segment([pos2(rect.left() + at, rect.top()), pos2(rect.left() + at, rect.bottom())], line);
        painter.line_segment([pos2(rect.left(), rect.top() + at), pos2(rect.right(), rect.top() + at)], line);
    }
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, t.field_border), StrokeKind::Inside);

    // The points: each one a widget that takes focus, the keys and a drag.
    let count = curve.points().len();
    let mut removed = None;
    let mut focus_after = held.focus.take();
    for i in 0..count {
        let Some(p) = curve.points().get(i).copied() else { break };
        let point_id = id.with(("point", i));
        let centre = screen(rect, p);
        let response = ui.interact(Rect::from_center_size(centre, Vec2::splat(GRAB * 2.0)), point_id, Sense::click_and_drag());
        if focus_after == Some(i) {
            response.request_focus();
            focus_after = None;
        }
        let started = response.drag_started_by(PointerButton::Primary);
        if started || response.clicked_by(PointerButton::Primary) {
            response.request_focus();
        }
        if started {
            held.dragging = Some(i);
        }
        let label = point_name(i);
        let value = point_value(p);
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::ListItem, true, label.clone());
            info.current_text_value = Some(value.clone());
            info
        });
        ui.ctx().accesskit_node_builder(point_id, |node| {
            node.set_position_in_set(i + 1);
            node.set_size_of_set(count);
        });
        if response.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(point_id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
            if let Some(edit) = key_edit(ui, &mut curve, i) {
                edited = true;
                match edit {
                    KeyEdit::Moved(j) if j != i => focus_after = Some(j),
                    KeyEdit::Moved(_) => {}
                    KeyEdit::Added(j) => focus_after = Some(j),
                    KeyEdit::Removed => {
                        removed = Some(i);
                        focus_after = Some(i.saturating_sub(1));
                    }
                }
            }
        }
    }

    // A drag moves its point; let go far enough outside the grid, a point between the ends goes.
    if let Some(i) = held.dragging {
        let dragging = ui.input(|input| input.pointer.primary_down());
        if let Some(at) = pointer {
            if dragging {
                held.dragging = curve.move_to(i, grid(rect, at));
                edited = true;
            } else {
                if outside_px(ui, rect, at) > REMOVE_OUTSIDE_PX && curve.remove(i) {
                    removed = Some(i);
                    edited = true;
                }
                held.dragging = None;
            }
        }
        if !dragging {
            held.dragging = None;
        }
    }
    if removed.is_some() && held.dragging.is_some() {
        held.dragging = None;
    }
    held.focus = focus_after;

    if edited {
        fields.set(KEY, FieldValue::Json(curve.native()));
    }
    // The line is the filter's own curve, one sample for each row of the grid.
    let drawn = ShearCurve::new(&engine_points(fields));
    let line: Vec<Pos2> = (0..SIDE as usize).map(|row| screen(rect, [drawn.at(row as f64 / (BOTTOM - TOP)) * 64.0, TOP + row as f64])).collect();
    painter.add(egui::Shape::line(line, Stroke::new(1.5, t.text)));
    let focused = ui.memory(|m| m.focused());
    for (i, p) in Curve::of(fields).points().iter().enumerate() {
        let square = Rect::from_center_size(screen(rect, *p), Vec2::splat(HANDLE * 2.0));
        let fill = if focused == Some(id.with(("point", i))) { t.accent } else { Color32::TRANSPARENT };
        painter.rect_filled(square, 0.0, fill);
        painter.rect_stroke(square, 0.0, Stroke::new(1.0, t.text), StrokeKind::Inside);
    }
    ui.data_mut(|d| d.insert_temp(id, held));
    grid_response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, tl!("Shear curve")));
    grid_response.on_hover_text(tl!(
        "Click to add a point, drag a point to move it, and drag a point between the ends out of the grid to remove it. Tab chooses a point, the arrow keys move it (with Shift by 8), Insert or + adds one, and Delete removes one."
    ))
}

/// What a key did to the focused point.
enum KeyEdit {
    Moved(usize),
    Added(usize),
    Removed,
}

/// The keys of the focused point `i`: the arrows move it, Insert or + adds one after it, Delete or Backspace removes it.
fn key_edit(ui: &mut egui::Ui, curve: &mut Curve, i: usize) -> Option<KeyEdit> {
    let p = *curve.points().get(i)?;
    let steps = [(Key::ArrowLeft, -1.0, 0.0), (Key::ArrowRight, 1.0, 0.0), (Key::ArrowUp, 0.0, -1.0), (Key::ArrowDown, 0.0, 1.0)];
    for (key, dx, dy) in steps {
        let step = if ui.input_mut(|input| input.consume_key(Modifiers::SHIFT, key)) {
            BIG_STEP
        } else if ui.input_mut(|input| input.consume_key(Modifiers::NONE, key)) {
            1.0
        } else {
            continue;
        };
        return curve.move_to(i, [p[0].round() + dx * step, p[1].round() + dy * step]).map(KeyEdit::Moved);
    }
    if [Key::Insert, Key::Plus, Key::Equals].into_iter().any(|key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key))) {
        return curve.add_beside(i).map(KeyEdit::Added);
    }
    if [Key::Delete, Key::Backspace].into_iter().any(|key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key))) {
        return curve.remove(i).then_some(KeyEdit::Removed);
    }
    None
}

/// Keeps the curve of a confirmed Shear for the next opening: a custom row, which the framework's memory does not save.
/// A dialog that ran with Amount's bend alone leaves no curve, so the next opening draws that bend.
pub(crate) fn remember(ctx: &egui::Context, fields: &DialogFields) {
    let key = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
    let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
    match fields.get(KEY) {
        Some(curve) => saved.set(KEY, curve.clone()),
        None => drop(saved.remove(KEY)),
    }
    set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
}

/// The remembered curve into the `fields` a Shear dialog opens with.
pub(crate) fn restore(ctx: &egui::Context, fields: &mut DialogFields) {
    let key = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
    if fields.contains(KEY) {
        return;
    }
    if let Some(curve) = saved_value::<Option<DialogFields>>(ctx, &key).and_then(|saved| saved.get(KEY).cloned()) {
        fields.set(KEY, curve);
    }
}

/// A run from a script or an action into the remembered values `saved`: its curve when the engine took one, and no
/// curve when it bent the rows by Amount, so the dialog draws what ran. Whether anything changed.
pub(crate) fn remember_run(saved: &mut DialogFields, passed: &Map<String, Value>, curve_used: bool) -> bool {
    match passed.get(KEY) {
        Some(curve) if curve_used => {
            saved.set(KEY, FieldValue::Json(curve.clone()));
            true
        }
        _ if passed.contains_key(AMOUNT) => saved.remove(KEY).is_some(),
        _ => false,
    }
}
