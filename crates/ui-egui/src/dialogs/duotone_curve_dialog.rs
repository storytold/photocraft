//! The Duotone Curve dialog (#29011): an ink's curve as a graph and 13 percent fields, opened over Duotone Options by a
//! row's curve thumbnail.
//!
//! The graph runs from the image's 0 % gray (light, left) to 100 % (dark, right) with the ink amount from bottom to
//! top, over a 10 × 10 grid and a gray bar. Each field is the ink amount at one of the 13 grays the reference offers
//! (0, 5, 10, 20 … 90, 95, 100); an empty field is no point there. A click in the graph sets a point in the nearest of
//! those columns and selects its field; a drag moves a point up or down only, and a point between the ends dragged
//! out of the graph goes. The curve drawn is the one the ink prints with ([`DuotoneInk::density`]). OK hands the curve
//! to the Duotone Options row it came from ([`take`]); the document changes only with that dialog's OK. Load… and
//! Save… are left out until the curve files are specified.

use craft::behavior::{Codec as _, NumberCodec};
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::{Alert, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::Text;
use craft::ui::patterns::form_dialogs::{FieldValue, FormDialog, HostedParamDialog};
use craft::ui::runtime::env::Env;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, RangeAlert};
use photocraft_doc::DuotoneInk;
use serde_json::{Value, json};

use super::duotone_dialog::{InkRow, curve_key};
use crate::PhotocraftApp;

/// The grays (percent) that have a field, as in the reference.
pub(crate) const GRAYS: [f64; 13] = [0.0, 5.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 95.0, 100.0];

/// The fields' range, in percent.
const RANGE: std::ops::RangeInclusive<f64> = 0.0..=100.0;

/// The sizes of the dialog's drawn parts, in points, from the theme's control height (`interact_size`) and spacing, so
/// every theme and scale applies (rule 14).
#[derive(Clone, Copy)]
struct Metrics {
    /// The graph's side.
    graph: f32,
    /// How far past the graph a dragged point goes away, and how near a press picks a point.
    reach: f32,
    /// The gray bar's height and its gap under the graph.
    bar: f32,
    gap: f32,
    /// The width of a field's label, and the space between the graph and the fields.
    label: f32,
    between: f32,
    /// A point's marker and the line's width.
    marker: f32,
    line: f32,
}

impl Metrics {
    fn of(ui: &egui::Ui) -> Self {
        let unit = ui.spacing().interact_size.y;
        let space = ui.spacing().item_spacing;
        Metrics {
            graph: unit * 11.0,
            reach: unit * 0.4,
            bar: unit * 0.5,
            gap: space.y,
            label: unit * 1.6,
            between: space.x * 1.5,
            marker: unit / 3.0,
            line: unit / 12.0,
        }
    }
}

/// An ink curve in percent: `[gray, ink]` by increasing gray.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Curve {
    pub points: Vec<[f64; 2]>,
}

/// One decimal, as the fields take it (12.34 is 12.3).
fn one_decimal(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn same_gray(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

impl Curve {
    /// The ink amount at `gray`, when the curve has a point there.
    pub(crate) fn at(&self, gray: f64) -> Option<f64> {
        self.points.iter().find(|[x, _]| same_gray(*x, gray)).map(|[_, y]| *y)
    }

    /// The field of column `col`: the ink amount at that gray, `None` for no point.
    pub(crate) fn field(&self, col: usize) -> Option<f64> {
        GRAYS.get(col).and_then(|gray| self.at(*gray))
    }

    /// Sets the point at `gray` to `value` (clamped to 0–100, one decimal), or removes it (`None`).
    fn set_at(&mut self, gray: f64, value: Option<f64>) {
        self.points.retain(|[x, _]| !same_gray(*x, gray));
        if let Some(v) = value.filter(|v| v.is_finite()) {
            self.points.push([gray, one_decimal(v.clamp(*RANGE.start(), *RANGE.end()))]);
            self.points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        }
    }

    /// A field's edit: a number sets the point of its column, an empty field removes it, except that clearing the 0
    /// field puts back 0.
    pub(crate) fn set_field(&mut self, col: usize, value: Option<f64>) {
        let Some(&gray) = GRAYS.get(col) else { return };
        let value = if col == 0 { Some(value.unwrap_or(0.0)) } else { value };
        self.set_at(gray, value);
    }

    /// The ink this curve prints with, as `image.mode.duotone` builds it.
    pub(crate) fn ink(&self) -> DuotoneInk {
        InkRow { color: None, name: String::new(), curve: self.points.clone() }.ink()
    }
}

/// The column nearest to `gray` (percent).
pub(crate) fn nearest_column(gray: f64) -> usize {
    GRAYS.iter().enumerate().min_by(|(_, a), (_, b)| (**a - gray).abs().total_cmp(&(**b - gray).abs())).map_or(0, |(i, _)| i)
}

/// The dialog, over the Duotone Options dialog `parent`, editing ink `ink`'s curve.
pub(crate) struct DuotoneCurveDialog {
    parent: DialogId,
    ink: usize,
    curve: Curve,
    /// The curve as the rows gave it, and the same with every point moved to its column: OK without an edit hands the
    /// rows' own points back.
    original: Vec<[f64; 2]>,
    opened: Curve,
    /// The field to select in the next pass: the 0 field at opening, a clicked column's after.
    focus: Option<usize>,
    /// The gray of the point being dragged, and whether the pointer is out of the graph.
    drag: Option<(f64, bool)>,
    /// The number typed past 0–100, for the host to show the range alert over the dialog.
    alert: Option<f64>,
}

impl DuotoneCurveDialog {
    /// The graph and the fields show a point between two columns at the nearest column, as they have one per column.
    /// The row's own points are kept until the curve is edited: OK on the curve as it opened hands them back, and any
    /// other OK hands back the points as shown.
    pub(crate) fn new(parent: DialogId, ink: usize, points: Vec<[f64; 2]>) -> Self {
        let original = points.clone();
        let mut curve = Curve::default();
        for [gray, amount] in points {
            curve.set_at(GRAYS[nearest_column(gray)], Some(amount));
        }
        DuotoneCurveDialog { parent, ink, opened: curve.clone(), curve, original, focus: Some(0), drag: None, alert: None }
    }

    #[cfg(test)]
    pub(crate) fn curve(&self) -> &Curve {
        &self.curve
    }
}

/// The range alert of a value typed past 0–100, in the app's words.
fn range_alert(env: &Env, typed: f64) -> Alert<'static> {
    let mut bounds = RangeAlert::new(typed, typed.clamp(*RANGE.start(), *RANGE.end()), RANGE);
    bounds.decimals = 0..=1;
    Alert::range(tl!("PhotoCraft"), &bounds, env)
}

/// The numbers as the fields show them: to a decimal, in the user's number format.
fn number_codec(ui: &egui::Ui) -> NumberCodec {
    NumberCodec::new(Env::of(ui).units().reader(None), 1)
}

/// The graph's description for assistive technology (its name is "Duotone curve graph"): every point's gray and ink amount, worded as the fields show
/// them, and that the fields edit the same points.
fn description(curve: &Curve, codec: &NumberCodec) -> String {
    let shown = |v: f64| codec.format(&Some(v));
    let points: Vec<String> =
        curve.points.iter().map(|[x, y]| crate::i18n::fmt(tl!("{gray}% gray: {ink}% ink"), &[("gray", &shown(*x)), ("ink", &shown(*y))])).collect();
    crate::i18n::fmt(tl!("{points}. Click or drag to set a point; the fields beside it edit the same points."), &[("points", &points.join(", "))])
}

/// The curve the ink prints with, sampled for drawing: `[gray, ink]` in percent, cut off at 0 and 100 by the ink's own
/// density ([`DuotoneInk::density`]).
pub(crate) fn plotted(curve: &Curve) -> Vec<[f64; 2]> {
    let ink = curve.ink();
    (0..=200).map(|k| f64::from(k) / 2.0).map(|x| [x, f64::from(ink.density((x / 100.0) as f32)) * 100.0]).collect()
}

/// The graph: grid, gray bar, the printed curve and its points; clicks and drags edit `curve`.
fn graph(ui: &mut egui::Ui, curve: &mut Curve, focus: &mut Option<usize>, drag: &mut Option<(f64, bool)>) {
    let sizes = Metrics::of(ui);
    let codec = number_codec(ui);
    let (whole, response) = ui.allocate_exact_size(egui::vec2(sizes.graph, sizes.graph + sizes.gap + sizes.bar), egui::Sense::CLICK | egui::Sense::DRAG);
    let rect = egui::Rect::from_min_size(whole.min, egui::vec2(sizes.graph, sizes.graph));
    let bar = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() + sizes.gap), egui::pos2(rect.right(), whole.bottom()));
    let to_screen = |[x, y]: [f64; 2]| egui::pos2(rect.left() + (x / 100.0) as f32 * rect.width(), rect.bottom() - (y / 100.0) as f32 * rect.height());
    let gray_at = |p: egui::Pos2| f64::from(((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0)) * 100.0;
    let ink_at = |p: egui::Pos2| one_decimal(f64::from(((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0)) * 100.0);

    if let Some(pos) = response.interact_pointer_pos() {
        if response.drag_started() {
            // The point under the press, not under where the drag has got to by now.
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let near =
                curve.points.iter().map(|p| (p[0], to_screen(*p).distance(origin))).filter(|(_, d)| *d <= sizes.reach).min_by(|a, b| a.1.total_cmp(&b.1));
            *drag = near.map(|(gray, _)| (gray, false));
        }
        if let Some((gray, outside)) = drag.as_mut()
            && response.dragged()
        {
            *outside = !rect.expand(sizes.reach).contains(pos);
            if !*outside {
                curve.set_at(*gray, Some(ink_at(pos)));
                *focus = GRAYS.iter().position(|g| same_gray(*g, *gray));
            }
        }
        // A click on the gray bar under the graph is no aim at a point.
        if response.clicked() && rect.contains(pos) {
            let col = nearest_column(gray_at(pos));
            curve.set_field(col, Some(ink_at(pos)));
            *focus = Some(col);
        }
    }
    if response.drag_stopped()
        && let Some((gray, outside)) = drag.take()
    {
        // Where the pointer let go, when the frame says: the move and the release can come in one frame.
        let released = response.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.latest_pos()));
        let outside = released.map_or(outside, |pos| !rect.expand(sizes.reach).contains(pos));
        if outside {
            if !same_gray(gray, 0.0) && !same_gray(gray, 100.0) {
                curve.set_at(gray, None);
            }
        } else if let Some(pos) = released {
            // `dragged()` is over on the release frame, so the height the pointer let go at is set here.
            curve.set_at(gray, Some(ink_at(pos)));
            *focus = GRAYS.iter().position(|g| same_gray(*g, gray));
        }
    }

    let painter = ui.painter_at(whole);
    let visuals = ui.visuals();
    painter.rect_filled(rect, 0.0, visuals.extreme_bg_color);
    let grid = visuals.widgets.noninteractive.bg_stroke;
    for k in 1..10 {
        let t = k as f32 / 10.0;
        let x = rect.left() + t * rect.width();
        let y = rect.top() + t * rect.height();
        painter.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], grid);
        painter.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], grid);
    }
    painter.rect_stroke(rect, 0.0, grid, egui::StrokeKind::Inside);
    // The gray bar: the image's grays from light (left) to dark (right). Content colours.
    let steps = 32;
    for k in 0..steps {
        let x0 = bar.left() + bar.width() * k as f32 / steps as f32;
        let x1 = bar.left() + bar.width() * (k + 1) as f32 / steps as f32;
        let level = (255.0 * (1.0 - k as f32 / (steps - 1) as f32)).round() as u8;
        painter.rect_filled(egui::Rect::from_min_max(egui::pos2(x0, bar.top()), egui::pos2(x1 + 0.5, bar.bottom())), 0.0, egui::Color32::from_gray(level));
    }
    painter.rect_stroke(bar, 0.0, grid, egui::StrokeKind::Inside);
    // The curve the ink prints with, cut off at 0 and 100 by the ink's own density.
    let line = egui::Stroke::new(sizes.line, visuals.strong_text_color());
    let samples: Vec<egui::Pos2> = plotted(curve).into_iter().map(&to_screen).collect();
    painter.add(egui::Shape::line(samples, line));
    // A point dragged out of the graph goes, when released, unless it is an end: those stay.
    let hidden = drag.filter(|(gray, outside)| *outside && !same_gray(*gray, 0.0) && !same_gray(*gray, 100.0)).map(|(gray, _)| gray);
    for p in &curve.points {
        if hidden.is_some_and(|gray| same_gray(gray, p[0])) {
            continue;
        }
        painter.rect_stroke(egui::Rect::from_center_size(to_screen(*p), egui::vec2(sizes.marker, sizes.marker)), 0.0, line, egui::StrokeKind::Middle);
    }
    let text = description(curve, &codec);
    // A pointer surface with no key action of its own: a picture named for what it draws, with the points in its
    // description; the fields beside it are the keyboard's way to the same points.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tl!("Duotone curve graph")));
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_description(text));
}

/// The 13 fields in two columns beside the graph; an edit sets or clears its column's point.
fn fields(ui: &mut egui::Ui, curve: &mut Curve, focus: &mut Option<usize>, alert: &mut Option<f64>) {
    let sizes = Metrics::of(ui);
    let codec = number_codec(ui);
    let column = |ui: &mut egui::Ui, cols: std::ops::Range<usize>, curve: &mut Curve, focus: &mut Option<usize>, alert: &mut Option<f64>| {
        ui.vertical(|ui| {
            for col in cols {
                let Some(gray) = GRAYS.get(col).copied() else { continue };
                ui.horizontal(|ui| {
                    // A fixed label column, so the fields of a column line up.
                    let size = egui::vec2(sizes.label, ui.spacing().interact_size.y);
                    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        Text::new(format!("{gray}:")).role(TypeRole::Label).show(ui);
                    });
                    // The name starts with the visible label.
                    let name = crate::i18n::fmt(tl!("{gray}: Ink at {gray}% gray"), &[("gray", &format!("{gray}"))]);
                    let shown = NumberField::new(name, Bind::given(curve.field(col)))
                        .id_salt(("duotone-curve-field", col))
                        .range(RANGE)
                        .step(1.0)
                        .commit_decimals(1)
                        .codec(codec.clone())
                        .show(ui);
                    if let Some(out) = &shown.out_of_range {
                        *alert = Some(out.typed);
                    }
                    if let Some(value) = shown.edit.events.landed() {
                        curve.set_field(col, *value);
                    }
                    if *focus == Some(col) {
                        shown.edit.response.request_focus();
                        *focus = None;
                    }
                });
            }
        });
    };
    column(ui, 0..7, curve, focus, alert);
    column(ui, 7..GRAYS.len(), curve, focus, alert);
}

impl StackDialog for DuotoneCurveDialog {
    type Result = (DialogId, usize, Vec<[f64; 2]>);

    fn id(&self) -> DialogId {
        dialog_id("photocraft.duotoneCurve")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<Self::Result>> {
        let DuotoneCurveDialog { parent, ink, curve, original, opened, focus, drag, alert } = self;
        let mut typed = None;
        let shown = FormDialog::new(tl!("Duotone Curve").to_string(), Bind::bound(curve)).alt_resets(false).show(ui, |ui, _, curve| {
            ui.horizontal(|ui| {
                graph(ui, curve, focus, drag);
                let between = Metrics::of(ui).between;
                ui.add_space(between);
                fields(ui, curve, focus, &mut typed);
            });
            // A value past the range holds OK and Enter in this pass, so the alert shows over the open dialog.
            typed.is_none()
        });
        if typed.is_some() {
            *alert = typed;
        }
        match (shown.accepted, shown.closed) {
            (Some(curve), _) => Some(DialogResult::Ok((*parent, *ink, if curve == *opened { original.clone() } else { curve.points }))),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Self::Result> {
        Some((self.parent, self.ink, if self.curve == self.opened { self.original.clone() } else { self.curve.points.clone() }))
    }

    /// `ink` (its row) and one entry per field, keyed by its gray: the ink amount, or `null` for no point.
    fn json_fields(&self) -> Option<Value> {
        let mut map = serde_json::Map::new();
        map.insert("ink".into(), json!(self.ink));
        for (col, gray) in GRAYS.iter().enumerate() {
            map.insert(format!("{gray}"), json!(self.curve.field(col)));
        }
        Some(Value::Object(map))
    }

    /// Sets a field, keyed by its gray, as typing would: a number past 0–100 becomes the nearest limit with the range
    /// alert, `null` clears it.
    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if field == "ink" {
            // Read with the fields, so a read and write back of all of them works; it only names the row.
            return if value.as_f64() == Some(self.ink as f64) { Ok(()) } else { Err("`ink` names the row this curve belongs to and is read-only".into()) };
        }
        let col = GRAYS
            .iter()
            .position(|gray| format!("{gray}") == field)
            .ok_or_else(|| format!("the Duotone Curve dialog has no field `{field}`; its fields are 0, 5, 10, 20, 30, 40, 50, 60, 70, 80, 90, 95 and 100"))?;
        let value = match value {
            Value::Null => None,
            other => Some(other.as_f64().filter(|v| v.is_finite()).ok_or_else(|| format!("`{field}` is a number from 0 to 100, or null"))?),
        };
        // As the field takes it: to a decimal, then past 0–100 or not.
        if let Some(typed) = value.map(one_decimal).filter(|v| !RANGE.contains(v)) {
            self.alert = Some(typed);
        }
        self.curve.set_field(col, value);
        ctx.request_repaint();
        Ok(())
    }
}

/// Opens the dialog for ink `ink` of the Duotone Options dialog `parent`, with its curve.
pub(crate) fn open(app: &mut PhotocraftApp, parent: DialogId, ink: usize, points: Vec<[f64; 2]>) -> DialogId {
    app.framework.dialogs.open_child(DuotoneCurveDialog::new(parent, ink, points), parent)
}

/// Cancels an open Duotone Curve dialog whose ink is past the `live` inks of the type.
pub(crate) fn close_for_dropped_row(app: &mut PhotocraftApp, live: usize) {
    let dropped = app.framework.dialogs.get_mut::<DuotoneCurveDialog>().filter(|dialog| dialog.ink > live).map(|dialog| dialog.id());
    if let Some(id) = dropped {
        let ctx = app.ctx().clone();
        app.framework.dialogs.cancel_by_id(&ctx, id);
    }
}

/// Shows the dialog's range alerts over it, and hands an OK's curve to its Duotone Options row, with the thumbnail and
/// the gradient bar following. Cancel leaves the row as it was.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(dialog) = app.framework.dialogs.get_mut::<DuotoneCurveDialog>()
        && let Some(typed) = dialog.alert.take()
    {
        let id = dialog.id();
        crate::dialogs::alerts::show_under(app, range_alert(&Env::of_root(ctx), typed), Some(id));
    }
    if let Some(DialogResult::Ok((parent, ink, points))) = app.framework.dialogs.take::<DuotoneCurveDialog>()
        && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(parent)
        // An ink the type no longer has takes no curve.
        && ink <= super::duotone_dialog::live(dialog.fields())
    {
        dialog.set_field(curve_key(ink), FieldValue::Json(json!(points)));
    }
}

#[cfg(test)]
#[path = "duotone_curve_dialog_tests.rs"]
mod duotone_curve_dialog_tests;
