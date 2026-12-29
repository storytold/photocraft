//! The small square of lines a distortion dialog shows beside the image preview (#31629): a regular grid drawn where
//! the filter moves it. Pinch and Spherize (#32044) show 16 cells; Twirl and ZigZag can use the same drawing with their own mapping
//! (Twirl's and one of ZigZag's styles show two crossing lines instead, a variant of [`GridLines`] to add with them).
//!
//! A filter maps each output point to the point it reads from. The drawing takes that same mapping, so it follows the
//! filter, and solves it backwards to find where each point of the lines ends up. The square is the filter's ellipse
//! with its bounding box: `(-1, -1)` is the top left corner, `(1, 1)` the bottom right, `(0, 0)` the centre.

use craft::ui::patterns::form_dialogs::Param;
use craft::ui::runtime::env::Label;

/// The side of the square, in points, as the reference's.
pub(crate) const SIDE: f32 = 128.0;
/// Straight pieces per line, end to end: enough for smooth curves at [`SIDE`].
const STEPS: usize = 64;
/// Steps of the backwards solve per point.
const SOLVE_STEPS: usize = 32;
/// How close the backwards solve gets, in the square's coordinates (a 128 pt side is 2).
const SOLVE_TOLERANCE: f32 = 1e-5;
/// How often the backwards solve halves a step that doesn't get closer before it gives up.
const HALVINGS: usize = 12;

/// Which lines the square shows before the filter moves them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridLines {
    /// A regular grid of this many cells across and down, its outer lines on the edge of the square.
    Cells(u32),
}

impl GridLines {
    /// The lines before the filter moves them, each as its two ends.
    fn straight(self) -> Vec<((f32, f32), (f32, f32))> {
        match self {
            GridLines::Cells(cells) => {
                let cells = cells.clamp(1, 64);
                (0..=cells)
                    .flat_map(|i| {
                        let at = -1.0 + 2.0 * i as f32 / cells as f32;
                        [((at, -1.0), (at, 1.0)), ((-1.0, at), (1.0, at))]
                    })
                    .collect()
            }
        }
    }
}

/// The lines of `lines` where the filter whose `source` mapping (output point to the point it reads from) moves them,
/// each as points along it in the square's coordinates.
pub(crate) fn polylines(lines: GridLines, source: impl Fn(f32, f32) -> (f32, f32)) -> Vec<Vec<(f32, f32)>> {
    lines
        .straight()
        .into_iter()
        .map(|((x0, y0), (x1, y1))| {
            (0..=STEPS)
                .map(|i| {
                    let t = i as f32 / STEPS as f32;
                    shown_at(&source, (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t))
                })
                .collect()
        })
        .collect()
}

/// Where the filter shows the point `read` it reads from: the output point `source` maps onto it, found by Newton's
/// method from `read` itself. A step that would not bring the mapped point closer is halved until it does (Spherize's
/// mapping is steep near the edge of its ellipse, where a full step overshoots). A point it can't find stays where the
/// solve got to, or at `read` if the mapping gives no number.
fn shown_at(source: &impl Fn(f32, f32) -> (f32, f32), read: (f32, f32)) -> (f32, f32) {
    const H: f32 = 1e-3;
    let miss = |at: (f32, f32)| {
        let (sx, sy) = source(at.0, at.1);
        (sx - read.0, sy - read.1)
    };
    let size = |(x, y): (f32, f32)| x.abs().max(y.abs());
    let mut at = read;
    let mut error = miss(at);
    for _ in 0..SOLVE_STEPS {
        if !error.0.is_finite() || !error.1.is_finite() {
            return read;
        }
        if size(error) < SOLVE_TOLERANCE {
            return at;
        }
        // The mapping's derivatives, from differences around the point.
        let (ax, ay) = source(at.0 + H, at.1);
        let (bx, by) = source(at.0 - H, at.1);
        let (cx, cy) = source(at.0, at.1 + H);
        let (dx, dy) = source(at.0, at.1 - H);
        let (j11, j21) = ((ax - bx) / (2.0 * H), (ay - by) / (2.0 * H));
        let (j12, j22) = ((cx - dx) / (2.0 * H), (cy - dy) / (2.0 * H));
        let det = j11 * j22 - j12 * j21;
        if !det.is_finite() || det.abs() < 1e-6 {
            return at;
        }
        let step = ((j22 * error.0 - j12 * error.1) / det, (j11 * error.1 - j21 * error.0) / det);
        // A step never jumps more than a quarter of the square, so a bend can't throw the solve far off.
        let length = (step.0 * step.0 + step.1 * step.1).sqrt();
        let mut scale = if length > 0.5 { 0.5 / length } else { 1.0 };
        let mut closer = None;
        for _ in 0..HALVINGS {
            let next = (at.0 - step.0 * scale, at.1 - step.1 * scale);
            let next_error = miss(next);
            if next.0.is_finite() && next.1.is_finite() && size(next_error) < size(error) {
                closer = Some((next, next_error));
                break;
            }
            scale *= 0.5;
        }
        let Some((next, next_error)) = closer else { return at };
        (at, error) = (next, next_error);
    }
    at
}

/// Draws the square: the lines of `lines` moved by `source` on the ground of a text field, in the text colour, so they
/// stand out in every theme. A screen reader reads it as a picture named `name`; it takes no focus and no clicks.
pub(crate) fn show(ui: &mut egui::Ui, name: &str, lines: GridLines, source: impl Fn(f32, f32) -> (f32, f32)) -> egui::Response {
    let t = crate::theme::Tokens::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(SIDE), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.field);
    // Half a point in from the edge, so the outer lines are as wide as the inner ones.
    let inner = rect.shrink(0.5);
    let to_screen = |(x, y): (f32, f32)| {
        egui::pos2(inner.center().x + x.clamp(-1.0, 1.0) * inner.width() / 2.0, inner.center().y + y.clamp(-1.0, 1.0) * inner.height() / 2.0)
    };
    let stroke = egui::Stroke::new(1.0, t.text);
    for line in polylines(lines, source) {
        painter.add(egui::Shape::line(line.into_iter().map(to_screen).collect(), stroke));
    }
    painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, t.field_border), egui::StrokeKind::Inside);
    let name = name.to_owned();
    response.widget_info(move || egui::WidgetInfo::labeled(egui::Role::Image, true, name.clone()));
    response
}

/// The key of Pinch's grid row. It starts with `__`, so the command never gets it.
pub(crate) const PINCH_GRID: &str = "__pinchGrid";

/// Pinch's row: the grid bent by the dialog's Amount, through the filter's own mapping, under the Amount row.
pub(crate) fn add_pinch(params: &mut Vec<Param>) {
    let grid = Param::custom(PINCH_GRID, Label::Empty, |ui, fields, _| {
        let amount = fields.number("amount").filter(|v| v.is_finite()).unwrap_or(50.0) as f32;
        show(ui, tl!("Pinch preview"), GridLines::Cells(16), move |u, v| pinch_source(u, v, amount))
    })
    .not_remembered();
    insert_after(params, "amount", grid);
}

/// Puts `row` right after the row `key`, or last if the dialog has none.
fn insert_after(params: &mut Vec<Param>, key: &str, row: Param) {
    let at = params.iter().position(|p| p.key == key).map_or(params.len(), |i| i + 1);
    params.insert(at, row);
}

/// Where Pinch at `amount` reads the point `(u, v)` of the square from.
pub(crate) fn pinch_source(u: f32, v: f32, amount: f32) -> (f32, f32) {
    photocraft_algo::pinch_source(u, v, amount).unwrap_or((u, v))
}

/// The key of Spherize's grid row. It starts with `__`, so the command never gets it.
pub(crate) const SPHERIZE_GRID: &str = "__spherizeGrid";

/// Spherize's row: the grid bent by the dialog's Amount and Mode, through the filter's own mapping, under the Mode row.
pub(crate) fn add_spherize(params: &mut Vec<Param>) {
    let grid = Param::custom(SPHERIZE_GRID, Label::Empty, |ui, fields, _| {
        let amount = fields.number("amount").filter(|v| v.is_finite()).unwrap_or(100.0) as f32;
        let mode = spherize_mode(fields.text("mode"));
        show(ui, tl!("Spherize preview"), GridLines::Cells(16), move |u, v| spherize_source(u, v, amount, mode))
    })
    .not_remembered();
    let after = if params.iter().any(|p| p.key == "mode") { "mode" } else { "amount" };
    insert_after(params, after, grid);
}

/// The mode the command reads from the dialog's `mode` value: Normal for anything it doesn't know, as the command does.
pub(crate) fn spherize_mode(mode: Option<&str>) -> photocraft_algo::SpherizeMode {
    match mode {
        Some("horizontalOnly") => photocraft_algo::SpherizeMode::HorizontalOnly,
        Some("verticalOnly") => photocraft_algo::SpherizeMode::VerticalOnly,
        _ => photocraft_algo::SpherizeMode::Normal,
    }
}

/// Where Spherize at `amount` in `mode` reads the point `(u, v)` of the square from.
pub(crate) fn spherize_source(u: f32, v: f32, amount: f32, mode: photocraft_algo::SpherizeMode) -> (f32, f32) {
    photocraft_algo::spherize_source(u, v, amount, mode).unwrap_or((u, v))
}
