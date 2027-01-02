//! The small square of lines a distortion dialog shows beside the image preview (#31629): a regular grid drawn where
//! the filter moves it. Pinch and Spherize (#32044) show 16 cells; ZigZag (#32473) shows 16 cells or, Around Center,
//! two crossing lines ([`GridLines::Cross`]). Twirl can use the same drawing with its own mapping.
//!
//! A filter maps each output point to the point it reads from. The drawing takes that same mapping, so it follows the
//! filter, and solves it backwards to find where each point of the lines ends up ([`show`]). A filter whose mapping
//! folds, as ZigZag's does at high values, has no single answer there; it passes where each point moves instead
//! ([`show_moved`]). The square is the filter's ellipse with its bounding box: `(-1, -1)` is the top left corner,
//! `(1, 1)` the bottom right, `(0, 0)` the centre.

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
    /// One line down and one across, through the centre.
    Cross,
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
            GridLines::Cross => vec![((0.0, -1.0), (0.0, 1.0)), ((-1.0, 0.0), (1.0, 0.0))],
        }
    }
}

/// The lines of `lines` where the filter whose `source` mapping (output point to the point it reads from) moves them,
/// each as points along it in the square's coordinates.
pub(crate) fn polylines(lines: GridLines, source: impl Fn(f32, f32) -> (f32, f32)) -> Vec<Vec<(f32, f32)>> {
    placed(lines, |at| shown_at(&source, at))
}

/// The lines of `lines` with each point where `moved` puts it, in the square's coordinates. A point `moved` gives no
/// number for stays.
pub(crate) fn polylines_moved(lines: GridLines, moved: impl Fn(f32, f32) -> (f32, f32)) -> Vec<Vec<(f32, f32)>> {
    placed(lines, |(x, y)| {
        let (mx, my) = moved(x, y);
        if mx.is_finite() && my.is_finite() { (mx, my) } else { (x, y) }
    })
}

/// The lines of `lines`, each as points along it, every one where `place` puts it.
fn placed(lines: GridLines, place: impl Fn((f32, f32)) -> (f32, f32)) -> Vec<Vec<(f32, f32)>> {
    lines
        .straight()
        .into_iter()
        .map(|((x0, y0), (x1, y1))| {
            (0..=STEPS)
                .map(|i| {
                    let t = i as f32 / STEPS as f32;
                    place((x0 + (x1 - x0) * t, y0 + (y1 - y0) * t))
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
    draw(ui, name, polylines(lines, source))
}

/// Draws the square as [`show`] does, with each point of `lines` where `moved` puts it.
pub(crate) fn show_moved(ui: &mut egui::Ui, name: &str, lines: GridLines, moved: impl Fn(f32, f32) -> (f32, f32)) -> egui::Response {
    draw(ui, name, polylines_moved(lines, moved))
}

/// `lines` cut where they leave the square (-1..=1 on both axes): a stretch outside is left out, not drawn along the
/// edge, and what lies inside stays as it is. A line that leaves and comes back becomes two.
pub(crate) fn inside_square(lines: Vec<Vec<(f32, f32)>>) -> Vec<Vec<(f32, f32)>> {
    let mut cut = Vec::new();
    for line in lines {
        let mut run: Vec<(f32, f32)> = Vec::new();
        for pair in line.windows(2) {
            let &[a, b] = pair else { continue };
            let Some((from, to)) = segment_inside(a, b) else {
                if run.len() > 1 {
                    cut.push(std::mem::take(&mut run));
                }
                run.clear();
                continue;
            };
            if run.last() != Some(&from) {
                if run.len() > 1 {
                    cut.push(std::mem::take(&mut run));
                }
                run.clear();
                run.push(from);
            }
            run.push(to);
        }
        if run.len() > 1 {
            cut.push(run);
        }
    }
    cut
}

/// The part of the segment from `a` to `b` inside the square, if any (Liang-Barsky). An end inside is kept exactly. The
/// edge has a hair of slack, a thousandth of a point at [`SIDE`], so an outer line a rounding error past it stays.
fn segment_inside(a: (f32, f32), b: (f32, f32)) -> Option<((f32, f32), (f32, f32))> {
    const EDGE: f32 = 1.0 + 1e-5;
    if ![a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
        return None;
    }
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut enter, mut leave) = (0f32, 1f32);
    for (p, q) in [(-dx, a.0 + EDGE), (dx, EDGE - a.0), (-dy, a.1 + EDGE), (dy, EDGE - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let t = q / p;
        if p < 0.0 {
            enter = enter.max(t);
        } else {
            leave = leave.min(t);
        }
        if enter > leave {
            return None;
        }
    }
    let at = |t: f32| {
        if t <= 0.0 {
            a
        } else if t >= 1.0 {
            b
        } else {
            (a.0 + dx * t, a.1 + dy * t)
        }
    };
    Some((at(enter), at(leave)))
}

/// Draws the square with `lines`, given in its coordinates.
fn draw(ui: &mut egui::Ui, name: &str, lines: Vec<Vec<(f32, f32)>>) -> egui::Response {
    let t = crate::theme::Tokens::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(SIDE), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.field);
    // Half a point in from the edge, so the outer lines are as wide as the inner ones.
    let inner = rect.shrink(0.5);
    let to_screen = |(x, y): (f32, f32)| egui::pos2(inner.center().x + x * inner.width() / 2.0, inner.center().y + y * inner.height() / 2.0);
    let stroke = egui::Stroke::new(1.0, t.text);
    for line in inside_square(lines) {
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

/// The key of ZigZag's grid row. It starts with `__`, so the command never gets it.
pub(crate) const ZIGZAG_GRID: &str = "__zigZagGrid";

/// ZigZag's row, under the Style row: the lines bent by the dialog's Amount, Ridges and Style, through the filter's own
/// mapping over the area the filter will ripple (Pond Ripples and Out From Center push by pixels).
pub(crate) fn add_zigzag(app: &mut crate::PhotocraftApp, params: &mut Vec<Param>) {
    let bounds = zigzag_bounds(app);
    add_zigzag_over(bounds, params);
}

/// The dialog of a saved ZigZag smart filter: its row draws over the canvas, whatever the selection or the targeted
/// channel, because the engine re-renders a smart filter over the canvas alone. The row `add_zigzag` put in `params`
/// is replaced; without a document it stays as it is.
pub(crate) fn over_canvas(app: &crate::PhotocraftApp, params: &mut Vec<Param>) {
    let Some(canvas) = app.session.active().map(|st| st.doc.bounds()).filter(|b| !b.is_empty()) else { return };
    if params.iter().any(|p| p.key == ZIGZAG_GRID) {
        params.retain(|p| p.key != ZIGZAG_GRID);
        add_zigzag_over(canvas, params);
    }
}

fn add_zigzag_over(bounds: photocraft_geom::Rect, params: &mut Vec<Param>) {
    let grid = Param::custom(ZIGZAG_GRID, Label::Empty, move |ui, fields, _| {
        let (amount, ridges) = zigzag_values(fields.number("amount"), fields.number("ridges"));
        let style = zigzag_style(fields.text("style"));
        show_moved(ui, tl!("ZigZag preview"), zigzag_lines(style), zigzag_moved(bounds, amount, ridges, style))
    })
    .not_remembered();
    let after = ["style", "ridges", "amount"].into_iter().find(|key| params.iter().any(|p| p.key == *key)).unwrap_or("amount");
    insert_after(params, after, grid);
}

/// The Amount and Ridges the filter runs with, from the dialog's values: a missing or non-finite value is the default
/// (10 and 5), and a fraction runs as the whole number the fields show (`command_params` rounds both the same way), so
/// a saved Ridges of 0.4 draws straight lines, as the filter leaves the picture unchanged.
pub(crate) fn zigzag_values(amount: Option<f64>, ridges: Option<f64>) -> (f32, f32) {
    let whole = |value: Option<f64>, default: f64| value.filter(|v| v.is_finite()).unwrap_or(default).round_ties_even() as f32;
    (whole(amount, 10.0), whole(ridges, 5.0))
}

/// The area a new ZigZag filter ripples (a saved smart filter's dialog uses [`over_canvas`] instead): the selection's
/// bounds, else the canvas, or the square's own size without a document. On a Smart Object the engine renders ZigZag over the canvas, not the object's own bounds and not the
/// selection; but with the object's mask, an alpha channel or the Quick Mask targeted the filter edits that channel
/// directly, over the selection's bounds (else the canvas), as on any other layer.
pub(crate) fn zigzag_bounds(app: &mut crate::PhotocraftApp) -> photocraft_geom::Rect {
    let side = SIDE as i32;
    let on_channel = crate::blur_pins::smart_layer_active(app) && crate::canvas::paint_target(app) != "pixels";
    let found = if on_channel {
        app.session
            .active()
            .map(|st| (st.doc.id, st.doc.selection.clone(), st.doc.bounds()))
            .map(|(doc, selection, canvas)| selection.map(|s| app.cached_bounds(u64::MAX - doc.0, &s)).filter(|b| !b.is_empty()).unwrap_or(canvas))
    } else {
        crate::blur_pins::document_bounds(app, false).map(|[x0, y0, x1, y1]| photocraft_geom::Rect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32))
    };
    found.filter(|b| !b.is_empty()).unwrap_or(photocraft_geom::Rect::new(0, 0, side, side))
}

/// The style the command reads from the dialog's `style` value: Pond Ripples for anything it doesn't know, as the
/// command does.
pub(crate) fn zigzag_style(style: Option<&str>) -> photocraft_algo::ZigZagStyle {
    match style {
        Some("aroundCenter") => photocraft_algo::ZigZagStyle::AroundCenter,
        Some("outFromCenter") => photocraft_algo::ZigZagStyle::OutFromCenter,
        _ => photocraft_algo::ZigZagStyle::PondRipples,
    }
}

/// The lines ZigZag's square shows in `style`, as the reference's: two crossing lines Around Center, else 16 cells.
pub(crate) fn zigzag_lines(style: photocraft_algo::ZigZagStyle) -> GridLines {
    match style {
        photocraft_algo::ZigZagStyle::AroundCenter => GridLines::Cross,
        _ => GridLines::Cells(16),
    }
}

/// Where ZigZag over `bounds` moves the point `(u, v)` of the square: the filter's mapping with the amount turned
/// around, which turns each point back by its angle Around Center (exactly where the filter shows it) and moves it
/// against the ripple's push in the other two styles. That is where the filter shows it while the ripples are gentle;
/// where they fold, the lines fold into the spiky shapes the reference shows.
pub(crate) fn zigzag_moved(bounds: photocraft_geom::Rect, amount: f32, ridges: f32, style: photocraft_algo::ZigZagStyle) -> impl Fn(f32, f32) -> (f32, f32) {
    let source = photocraft_algo::zigzag_source(bounds, -amount, ridges, style);
    let (rx, ry) = (bounds.width() as f32 / 2.0, bounds.height() as f32 / 2.0);
    let (cx, cy) = (bounds.x0 as f32 + rx, bounds.y0 as f32 + ry);
    // The filter takes and gives sample centres and works on pixel positions half a sample off them, around (cx, cy):
    // the half goes on before and comes off after, so the centre stays put on any size.
    move |u, v| match &source {
        Some(source) => {
            let (x, y) = source(cx + u * rx + 0.5, cy + v * ry + 0.5);
            ((x - 0.5 - cx) / rx, (y - 0.5 - cy) / ry)
        }
        None => (u, v),
    }
}
