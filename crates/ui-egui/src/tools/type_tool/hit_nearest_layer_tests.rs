//! #16612: in a crowded canvas a Type tool click edits the text under the pointer, or the text nearest it,
//! not a layer above whose click slop or empty bounds merely reach the point.

use egui::Modifiers;
use photocraft_doc::LayerId;
use photocraft_geom::Point;
use serde_json::json;

use super::layout::{hit_layer, layout};
use super::mask_replace_selection_tests::{click, new_app};
use crate::PhotocraftApp;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = new_app();
    app.ui.tool = Tool::Type;
    app
}

fn text(app: &mut PhotocraftApp, s: &str, x: f64, y: f64) -> LayerId {
    let made = app.run("type.create", json!({"text": s, "x": x, "y": y, "size": 20, "font": "Inter"})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// Document bounds `[x0, y0, x1, y1]` of line `line` of layer `id` (untransformed point text).
fn line_box(app: &mut PhotocraftApp, id: LayerId, line: usize) -> [f64; 4] {
    let (l, aff, _) = layout(app, id).unwrap();
    let ln = &l.lines[line];
    let a = aff.apply(Point::new(f64::from(ln.x0), f64::from(ln.baseline - ln.ascent)));
    let b = aff.apply(Point::new(f64::from(ln.x1), f64::from(ln.baseline + ln.descent)));
    [a.x, a.y, b.x, b.y]
}

/// The layer a real click at (`x`, `y`) opens for editing; the edit is committed again.
fn clicked(app: &mut PhotocraftApp, x: f64, y: f64) -> Option<LayerId> {
    click(app, x, y, Modifiers::NONE);
    let edited = app.ui.text_edit.as_ref().filter(|ed| !ed.created).map(|ed| LayerId(ed.layer));
    super::commit(app);
    edited
}

/// Two lines of type stacked half a click slop apart: the upper layer's slop reaches into the lower one's line.
#[test]
fn a_click_on_lower_text_inside_the_upper_layers_slop_edits_the_lower_text() {
    let mut app = app();
    let slop = 6.0 / f64::from(app.point_zoom());
    let lower = text(&mut app, "Lower words", 60.0, 200.0);
    let [x0, top, x1, bottom] = line_box(&mut app, lower, 0);
    // Same style, so the same line height: the upper line ends half a slop above the lower one.
    let upper = text(&mut app, "Upper words", 60.0, 200.0 - (bottom - top) - slop / 2.0);
    let upper_bottom = line_box(&mut app, upper, 0)[3];
    assert!(upper_bottom < top && top - upper_bottom < slop, "the layers sit within one slop of each other");
    let x = (x0 + x1) / 2.0;

    assert_eq!(clicked(&mut app, x, top + slop / 4.0), Some(lower), "on the lower text, a slop from the upper line");
    assert_eq!(clicked(&mut app, x, (top + bottom) / 2.0), Some(lower));
    assert_eq!(clicked(&mut app, x, upper_bottom - 1.0), Some(upper), "on the upper text");
    // In the gap, in both slops: the nearer text wins.
    let gap = top - upper_bottom;
    assert_eq!(hit_layer(&mut app, x, upper_bottom + gap / 4.0), Some(upper), "nearer the upper line");
    assert_eq!(hit_layer(&mut app, x, top - gap / 4.0), Some(lower), "nearer the lower line");
}

/// With the lower text open for editing, a press on its own line inside the upper layer's slop is the edit's caret, as
/// it is the lower layer's hit with no edit open; the upper text's own line still commits the edit.
#[test]
fn with_the_lower_text_open_a_press_on_it_inside_the_upper_layers_slop_keeps_the_edit() {
    let mut app = app();
    let slop = 6.0 / f64::from(app.point_zoom());
    let lower = text(&mut app, "Lower words", 60.0, 200.0);
    let [x0, top, x1, bottom] = line_box(&mut app, lower, 0);
    let upper = text(&mut app, "Upper words", 60.0, 200.0 - (bottom - top) - slop / 2.0);
    let upper_box = line_box(&mut app, upper, 0);
    let x = (x0 + x1) / 2.0;
    let y = top + slop / 4.0;
    assert!(y > upper_box[3] && y - upper_box[3] < slop, "the point is on the lower line, in the upper layer's slop");
    assert_eq!(hit_layer(&mut app, x, y), Some(lower));

    click(&mut app, x, (top + bottom) / 2.0, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower));
    let regions = super::layout::claimed_regions(&mut app);
    assert!(!regions.iter().any(|r| inside(r, x, y)), "the press does not commit the edit");
    let on_upper = ((upper_box[0] + upper_box[2]) / 2.0, (upper_box[1] + upper_box[3]) / 2.0);
    assert!(regions.iter().any(|r| inside(r, on_upper.0, on_upper.1)), "the upper text's own line still does");

    click(&mut app, x, y, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower), "the edit stays open");
}

/// Beside a short last line, inside the upper layer's bounds but on none of its lines, the lower text there wins.
#[test]
fn a_click_on_lower_text_beside_a_short_upper_line_edits_the_lower_text() {
    let mut app = app();
    let upper = text(&mut app, "A much wider first line\nI", 60.0, 200.0);
    let [_, top, short_end, bottom] = line_box(&mut app, upper, 1);
    let [_, first_top, wide_end, _] = line_box(&mut app, upper, 0);
    // Same style, so a layer made at y = 200 has its line where the upper's first is: shift it down to the second.
    let lower = text(&mut app, "lo", short_end + 30.0, 200.0 + top - first_top);
    app.run("layer.arrange.sendBackward", json!({"layer": lower.0})).unwrap();
    let [lx0, ly0, lx1, ly1] = line_box(&mut app, lower, 0);
    let (x, y) = ((lx0 + lx1) / 2.0, (ly0 + ly1) / 2.0);
    assert!(x > short_end && x < wide_end && y > top && y < bottom, "the point is in the upper layer's bounds, off its lines");

    assert_eq!(clicked(&mut app, x, y), Some(lower), "the text under the pointer, not the bounds above it");
    assert_eq!(clicked(&mut app, wide_end - 2.0, first_top + 2.0), Some(upper), "the upper text itself still edits");
}

/// With the upper text open for editing, the lower text's line inside the upper layer's bounds, off its lines, is
/// still the lower layer's press: it commits the edit there, and off that line the upper bounds stay the edit's.
#[test]
fn with_the_upper_text_open_a_press_on_lower_text_in_its_bounds_commits_the_edit() {
    let mut app = app();
    let upper = text(&mut app, "A much wider first line\nI", 60.0, 200.0);
    let [_, top, short_end, _] = line_box(&mut app, upper, 1);
    let [_, first_top, wide_end, _] = line_box(&mut app, upper, 0);
    let lower = text(&mut app, "lo", short_end + 30.0, 200.0 + top - first_top);
    app.run("layer.arrange.sendBackward", json!({"layer": lower.0})).unwrap();
    let [lx0, ly0, lx1, ly1] = line_box(&mut app, lower, 0);
    let (x, y) = ((lx0 + lx1) / 2.0, (ly0 + ly1) / 2.0);
    assert_eq!(hit_layer(&mut app, x, y), Some(lower));

    click(&mut app, wide_end - 2.0, first_top + 2.0, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(upper));
    let regions = super::layout::claimed_regions(&mut app);
    assert!(regions.iter().any(|r| inside(r, x, y)), "the lower line commits the edit");
    let off = ((short_end + lx0) / 2.0, y);
    assert!(!regions.iter().any(|r| inside(r, off.0, off.1)), "the upper bounds off that line stay the edit's");
}

/// With the lower text open for editing, its empty bounds beside a short line, only in the slop of an upper layer, are
/// the edit's (its bounds beat the upper slop, as with no edit open): a press there places the caret.
#[test]
fn with_the_lower_text_open_a_press_in_its_empty_bounds_inside_an_upper_slop_keeps_the_edit() {
    let mut app = app();
    let slop = 6.0 / f64::from(app.point_zoom());
    let lower = text(&mut app, "A much wider first line\nI", 60.0, 200.0);
    let [_, top, short_end, bottom] = line_box(&mut app, lower, 1);
    let [_, first_top, wide_end, _] = line_box(&mut app, lower, 0);
    // The upper text on the lower's second line, well right of its short end.
    let upper = text(&mut app, "up", short_end + 40.0, 200.0 + top - first_top);
    let [ux0, _, ux1, _] = line_box(&mut app, upper, 0);
    assert!(ux1 < wide_end, "the upper text lies in the lower layer's bounds");
    let (x, y) = (ux0 - slop / 2.0, (top + bottom) / 2.0);
    assert!(x > short_end, "the point is off the lower text's short line");
    assert_eq!(hit_layer(&mut app, x, y), Some(lower), "with no edit open, the bounds beat the upper slop");

    click(&mut app, wide_end - 2.0, first_top + 2.0, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower));
    let regions = super::layout::claimed_regions(&mut app);
    assert!(!regions.iter().any(|r| inside(r, x, y)), "the press does not commit the edit");
    let on_upper = ((ux0 + ux1) / 2.0, y);
    assert!(regions.iter().any(|r| inside(r, on_upper.0, on_upper.1)), "the upper text itself still does");
}

/// Document bounds of where layer `id` takes a press: its laid-out text box through its transform and its shown pixels.
fn hit_box(app: &mut PhotocraftApp, id: LayerId) -> craft::behavior::kurbo::Rect {
    let (l, aff, _) = layout(app, id).unwrap();
    let [x0, y0, x1, y1] = l.bounds().unwrap().map(f64::from);
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| aff.apply(Point::new(x, y)));
    let mut r = craft::behavior::kurbo::Rect::from_points((corners[0].x, corners[0].y), (corners[2].x, corners[2].y));
    for p in corners {
        r = r.union_pt((p.x, p.y));
    }
    let ink = super::text_layer(&app.session.active().unwrap().doc, id).unwrap().cache.as_ref().unwrap().content_bounds();
    r.union(craft::behavior::kurbo::Rect::new(f64::from(ink.x0), f64::from(ink.y0), f64::from(ink.x1), f64::from(ink.y1)))
}

/// Warped text is drawn off its laid-out lines: a click on its glyphs there edits it, not a line below that its
/// unbent lines miss.
#[test]
fn a_click_on_warped_glyphs_off_their_lines_edits_the_warped_text() {
    let mut app = app();
    let upper = text(&mut app, "Bent along an arc", 60.0, 200.0);
    let [x0, top, x1, bottom] = line_box(&mut app, upper, 0);
    app.run("type.warpText", json!({"style": "arc", "bend": 100})).unwrap();
    // A shown glyph pixel off the unbent line.
    let glyph = {
        let cache = super::text_layer(&app.session.active().unwrap().doc, upper).unwrap().cache.clone().unwrap();
        let r = cache.content_bounds();
        (r.y0..r.y1)
            .flat_map(|y| (r.x0..r.x1).map(move |x| (x, y)))
            .find(|&(x, y)| cache.rgba(x, y)[3] > 0.5 && (f64::from(y) + 1.0 < top || f64::from(y) > bottom + 1.0))
            .map(|(x, y)| (f64::from(x) + 0.5, f64::from(y) + 0.5))
            .expect("the arc bends some glyphs off the line")
    };
    let (x, y) = glyph;
    // Same style as the upper text: made at y = 200 its line would span `top..bottom`, so shift it onto the glyph.
    let lower = text(&mut app, "Lower line", x - 10.0, 200.0 + y - (top + bottom) / 2.0);
    app.run("layer.arrange.sendBackward", json!({"layer": lower.0})).unwrap();
    let [lx0, ly0, lx1, ly1] = line_box(&mut app, lower, 0);
    assert!(x > lx0 && x < lx1 && y > ly0 && y < ly1, "the glyph lies on the lower text's line");
    assert!(!(x > x0 && x < x1 && y > top && y < bottom), "and off the upper text's unbent line");

    assert_eq!(clicked(&mut app, x, y), Some(upper), "the glyph shown under the pointer, not the line below it");
}

/// The nearest text is nearest on the canvas: a layer scaled up is not nearer for being few of its own units away.
#[test]
fn near_both_texts_the_nearer_on_the_canvas_wins_whatever_their_scale() {
    let mut app = app();
    app.ui.views[0].zoom = 0.1;
    let slop = 6.0 / f64::from(app.point_zoom());
    let lower = text(&mut app, "Lo", 300.0, 250.0);
    app.run("edit.transform", json!({"scaleX": 400, "scaleY": 400})).unwrap();
    let big = hit_box(&mut app, lower);
    let upper = text(&mut app, "Up", 20.0, 250.0);
    let small = hit_box(&mut app, upper);
    // Its right edge 1.2 slops left of the scaled text, on the same height.
    let (dx, dy) = (big.x0 - 1.2 * slop - small.x1, big.center().y - small.center().y);
    app.run("edit.transform", json!({"dx": dx, "dy": dy})).unwrap();
    let small = hit_box(&mut app, upper);
    let gap = big.x0 - small.x1;
    let (x, y) = (small.x1 + 0.4 * gap, small.center().y);
    assert!(gap > 0.0 && 0.6 * gap < slop && y > big.y0 && y < big.y1, "the point is in both slops, nearer the small text");

    assert_eq!(hit_layer(&mut app, x, y), Some(upper));
}

/// Near a skewed text box, the distance is to its edge on the canvas: a press just below the box's bottom edge, far
/// from its ink, is within the slop.
#[test]
fn a_press_just_off_a_skewed_text_box_still_edits_it() {
    let mut app = app();
    let slop = 6.0 / f64::from(app.point_zoom());
    // Empty last lines keep the box's bottom edge far from the ink.
    let id = text(&mut app, "Skewed\n\n\n\n", 100.0, 100.0);
    app.run("edit.transform", json!({"matrix": [1, 0, 1, 1, 0, 0]})).unwrap();
    let (l, aff, _) = layout(&mut app, id).unwrap();
    let [x0, y0, x1, y1] = l.bounds().unwrap().map(f64::from);
    let quad = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| aff.apply(Point::new(x, y)));
    let (a, b) = (quad[2], quad[3]);
    let (ex, ey) = (a.x - b.x, a.y - b.y);
    // The unit normal of the bottom edge, pointing away from the box.
    let len = ex.hypot(ey);
    let (mut nx, mut ny) = (-ey / len, ex / len);
    let centre = quad.iter().fold((0.0, 0.0), |(sx, sy), p| (sx + p.x / 4.0, sy + p.y / 4.0));
    if nx * (a.x - centre.0) + ny * (a.y - centre.1) < 0.0 {
        (nx, ny) = (-nx, -ny);
    }
    let (x, y) = ((a.x + b.x) / 2.0 + 0.8 * slop * nx, (a.y + b.y) / 2.0 + 0.8 * slop * ny);
    let ink = super::text_layer(&app.session.active().unwrap().doc, id).unwrap().cache.as_ref().unwrap().content_bounds();
    assert!(f64::from(ink.y1) + slop < y, "the ink is out of reach");
    assert!(ex.abs() > 0.0 && (quad[1].x - quad[2].x).abs() > 1.0, "the box is skewed");

    assert_eq!(hit_layer(&mut app, x, y), Some(id));
}

/// Inside the bounds of warped text's ink but where no glyph is drawn, a line below there wins.
#[test]
fn a_click_between_warped_glyphs_edits_the_line_below() {
    let mut app = app();
    let upper = text(&mut app, "Bent along an arc", 60.0, 200.0);
    let [_, top, _, bottom] = line_box(&mut app, upper, 0);
    app.run("type.warpText", json!({"style": "arc", "bend": 100})).unwrap();
    // A clear pixel inside the ink's bounds, off the unbent line, with nothing drawn around it.
    let (x, y) = {
        let cache = super::text_layer(&app.session.active().unwrap().doc, upper).unwrap().cache.clone().unwrap();
        let r = cache.content_bounds();
        let clear = |x: i32, y: i32| (-2..=2).all(|d: i32| (-2..=2).all(|e: i32| cache.rgba(x + d, y + e)[3] == 0.0));
        (r.y0 + 2..r.y1 - 2)
            .flat_map(|y| (r.x0 + 2..r.x1 - 2).map(move |x| (x, y)))
            .find(|&(x, y)| clear(x, y) && (f64::from(y) + 1.0 < top || f64::from(y) > bottom + 1.0))
            .map(|(x, y)| (f64::from(x) + 0.5, f64::from(y) + 0.5))
            .expect("the arc leaves empty room inside its ink's bounds")
    };
    let lower = text(&mut app, "Lower line", x - 10.0, 200.0 + y - (top + bottom) / 2.0);
    app.run("layer.arrange.sendBackward", json!({"layer": lower.0})).unwrap();
    let [lx0, ly0, lx1, ly1] = line_box(&mut app, lower, 0);
    assert!(x > lx0 && x < lx1 && y > ly0 && y < ly1, "the point lies on the lower text's line");

    assert_eq!(clicked(&mut app, x, y), Some(lower), "the line under the pointer, not the empty bounds above it");
}

/// With the lower text open for editing under warped text, a press on its own line where no glyph is drawn is the
/// edit's caret: the warped layer's empty bounds do not claim it.
#[test]
fn with_the_lower_text_open_a_press_on_it_between_warped_glyphs_keeps_the_edit() {
    let mut app = app();
    let upper = text(&mut app, "Bent along an arc", 60.0, 200.0);
    let [_, top, _, bottom] = line_box(&mut app, upper, 0);
    app.run("type.warpText", json!({"style": "arc", "bend": 100})).unwrap();
    let (x, y) = {
        let cache = super::text_layer(&app.session.active().unwrap().doc, upper).unwrap().cache.clone().unwrap();
        let r = cache.content_bounds();
        let clear = |x: i32, y: i32| (-2..=2).all(|d: i32| (-2..=2).all(|e: i32| cache.rgba(x + d, y + e)[3] == 0.0));
        (r.y0 + 2..r.y1 - 2)
            .flat_map(|y| (r.x0 + 2..r.x1 - 2).map(move |x| (x, y)))
            .find(|&(x, y)| clear(x, y) && (f64::from(y) + 1.0 < top || f64::from(y) > bottom + 1.0))
            .map(|(x, y)| (f64::from(x) + 0.5, f64::from(y) + 0.5))
            .expect("the arc leaves empty room inside its ink's bounds")
    };
    let lower = text(&mut app, "Lower line", x - 10.0, 200.0 + y - (top + bottom) / 2.0);
    app.run("layer.arrange.sendBackward", json!({"layer": lower.0})).unwrap();
    assert_eq!(hit_layer(&mut app, x, y), Some(lower));

    click(&mut app, x, y, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower));
    let regions = super::layout::claimed_regions(&mut app);
    assert!(!regions.iter().any(|r| inside(r, x, y)), "the press does not commit the edit");
    click(&mut app, x, y, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower), "the edit stays open");
}

/// With warped text open for editing under a layer whose bounds are empty at the point, a press on one of its glyphs,
/// off its unbent line, is the edit's caret: it is that text's hit with no edit open, so it does not commit the edit.
#[test]
fn with_warped_text_open_a_press_on_its_glyph_inside_an_upper_layers_empty_bounds_keeps_the_edit() {
    let mut app = app();
    let lower = text(&mut app, "Bent along an arc", 60.0, 200.0);
    let [_, top, _, bottom] = line_box(&mut app, lower, 0);
    app.run("type.warpText", json!({"style": "arc", "bend": 100})).unwrap();
    // The inked pixel nearest the unbent line, a few pixels off it.
    let (x, y) = {
        let cache = super::text_layer(&app.session.active().unwrap().doc, lower).unwrap().cache.clone().unwrap();
        let r = cache.content_bounds();
        let off = |y: i32| (top - f64::from(y) - 1.0).max(f64::from(y) - bottom - 1.0);
        (r.y0..r.y1)
            .flat_map(|y| (r.x0..r.x1).map(move |x| (x, y)))
            .filter(|&(x, y)| cache.rgba(x, y)[3] > 0.0 && off(y) >= 2.0)
            .min_by(|a, b| off(a.1).total_cmp(&off(b.1)))
            .map(|(x, y)| (f64::from(x) + 0.5, f64::from(y) + 0.5))
            .expect("the arc draws glyphs off its unbent line")
    };
    // A two-line layer above, its short second line beside the point.
    let upper = text(&mut app, "Wide upper first line\ni", 0.0, 0.0);
    let [wx0, _, wx1, _] = line_box(&mut app, upper, 0);
    let [sx0, sy0, sx1, sy1] = line_box(&mut app, upper, 1);
    let (dx, dy) = (x - (wx0 + 0.6 * (wx1 - wx0)), y - (sy0 + sy1) / 2.0);
    app.run("edit.transform", json!({"layer": upper.0, "dx": dx, "dy": dy})).unwrap();
    let [sx0, sy0, sx1, sy1] = [sx0 + dx, sy0 + dy, sx1 + dx, sy1 + dy];
    assert!(x > sx1 && y > sy0 && y < sy1 && x > sx0, "the point is beside the short second line");
    assert_eq!(hit_layer(&mut app, x, y), Some(lower), "the glyph under the pointer, not the bounds above it");

    click(&mut app, x, y, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower));
    assert_eq!(hit_layer(&mut app, x, y), Some(lower), "still the edited text with the edit open");
    let regions = super::layout::claimed_regions(&mut app);
    assert!(!regions.iter().any(|r| inside(r, x, y)), "the press does not commit the edit");
    click(&mut app, x, y, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower), "the edit stays open");
}

/// Whether `(x, y)` lies inside the polygon `poly` (even-odd).
fn inside(poly: &[craft::behavior::kurbo::Point], x: f64, y: f64) -> bool {
    let mut odd = false;
    for (k, a) in poly.iter().enumerate() {
        let b = poly[(k + 1) % poly.len()];
        if (a.y > y) != (b.y > y) && x < a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x) {
            odd = !odd;
        }
    }
    odd
}

/// With another text being edited, a press in a scaled-down layer's slop goes to that layer, as it does with no edit
/// open: the band it claims from the edit is as wide on the canvas as the one `hit_layer` accepts.
#[test]
fn with_an_edit_open_a_press_near_scaled_down_text_still_reaches_it() {
    let mut app = app();
    let slop = 6.0 / f64::from(app.point_zoom());
    // Empty last lines keep the box's bottom edge far from the ink.
    let small = text(&mut app, "Small\n\n\n\n\n\n\n\n", 300.0, 100.0);
    app.run("edit.transform", json!({"scaleX": 10, "scaleY": 10})).unwrap();
    let (l, aff, _) = layout(&mut app, small).unwrap();
    let [x0, _, x1, y1] = l.bounds().unwrap().map(f64::from);
    let bottom = aff.apply(Point::new((x0 + x1) / 2.0, y1));
    let (x, y) = (bottom.x, bottom.y + 0.7 * slop);
    let ink = super::text_layer(&app.session.active().unwrap().doc, small).unwrap().cache.as_ref().unwrap().content_bounds();
    assert!(f64::from(ink.y1) + slop < y, "the ink is out of reach");
    assert_eq!(hit_layer(&mut app, x, y), Some(small), "with no edit open the press reaches the scaled text");

    // Another text just below, within the edit's move reach of the point, opened for editing.
    let edited = text(&mut app, "Edited", x - 20.0, y + 30.0);
    let [ex0, ey0, ex1, ey1] = line_box(&mut app, edited, 0);
    assert!(ey0 - y > slop, "the point is off the edited text");
    click(&mut app, (ex0 + ex1) / 2.0, (ey0 + ey1) / 2.0, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(edited));
    assert_eq!(hit_layer(&mut app, x, y), Some(small));

    let regions = super::layout::claimed_regions(&mut app);
    assert!(regions.iter().any(|r| inside(r, x, y)), "the press commits the edit for the scaled text, not the edit's move");
}

/// Diagonally past a corner of a text box, inside its slop square but further than the slop from the corner, the
/// press `hit_layer` finds and the area claimed from an open edit agree: the layer takes it.
#[test]
fn with_an_edit_open_a_press_past_a_text_box_corner_goes_where_hit_layer_finds() {
    let mut app = app();
    // Empty last lines keep the box's corner far from the ink.
    let near = text(&mut app, "Near\n\n\n", 100.0, 100.0);
    let (l, aff, _) = layout(&mut app, near).unwrap();
    let [_, _, x1, y1] = l.bounds().unwrap().map(f64::from);
    let corner = aff.apply(Point::new(x1, y1));
    // Another text below and right of the corner, within the edit's move reach of it, opened for editing.
    let edited = text(&mut app, "Edited", corner.x + 20.0, corner.y + 40.0);
    let [ex0, ey0, ex1, ey1] = line_box(&mut app, edited, 0);
    click(&mut app, (ex0 + ex1) / 2.0, (ey0 + ey1) / 2.0, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(edited));

    // The slop of the view the edit is open in.
    let slop = 6.0 / f64::from(app.point_zoom());
    let (x, y) = (corner.x + 0.9 * slop, corner.y + 0.9 * slop);
    let ink = super::text_layer(&app.session.active().unwrap().doc, near).unwrap().cache.as_ref().unwrap().content_bounds();
    assert!(f64::from(ink.y1) + slop < y, "the ink is out of reach");
    assert!((x - corner.x).hypot(y - corner.y) > slop, "the point is further than the slop from the corner");
    assert!(ey0 - y > slop, "the point is off the edited text");

    assert_eq!(hit_layer(&mut app, x, y), Some(near), "the slop reaches the box's corner square");
    let regions = super::layout::claimed_regions(&mut app);
    assert!(regions.iter().any(|r| inside(r, x, y)), "the press commits the edit for that text");
}

/// With the upper text open for editing and a lower text a little over a slop below it, in the gap the nearer text
/// takes the press: near the edited text it stays the edit's, near the lower text it commits the edit.
#[test]
fn with_the_upper_text_open_the_nearer_text_takes_a_press_between_them() {
    let mut app = app();
    let lower = text(&mut app, "Lower words", 60.0, 200.0);
    let upper = text(&mut app, "Upper words", 60.0, 100.0);
    let [ux0, uy0, ux1, uy1] = line_box(&mut app, upper, 0);
    // A first edit settles the view, and with it the slop.
    assert_eq!(clicked(&mut app, (ux0 + ux1) / 2.0, (uy0 + uy1) / 2.0), Some(upper));
    let slop = 6.0 / f64::from(app.point_zoom());
    // The upper text's box 1.3 slops above the lower one's.
    let dy = hit_box(&mut app, lower).y0 - 1.3 * slop - hit_box(&mut app, upper).y1;
    app.run("edit.transform", json!({"layer": upper.0, "dx": 0, "dy": dy})).unwrap();
    let [ux0, uy0, ux1, uy1] = line_box(&mut app, upper, 0);
    click(&mut app, (ux0 + ux1) / 2.0, (uy0 + uy1) / 2.0, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(upper));
    assert_eq!(6.0 / f64::from(app.point_zoom()), slop, "the view stayed");

    let (lower_box, upper_box) = (hit_box(&mut app, lower), hit_box(&mut app, upper));
    let gap = lower_box.y0 - upper_box.y1;
    assert!(gap > slop && 0.7 * gap < slop, "a point a third into the gap is in both slops");
    let x = (lower_box.x0.max(upper_box.x0) + lower_box.x1.min(upper_box.x1)) / 2.0;
    let (near_upper, near_lower) = (upper_box.y1 + 0.3 * gap, lower_box.y0 - 0.3 * gap);
    assert_eq!(hit_layer(&mut app, x, near_upper), Some(upper));
    assert_eq!(hit_layer(&mut app, x, near_lower), Some(lower));

    let regions = super::layout::claimed_regions(&mut app);
    assert!(!regions.iter().any(|r| inside(r, x, near_upper)), "nearer the edited text the press stays the edit's");
    assert!(regions.iter().any(|r| inside(r, x, near_lower)), "nearer the lower text it commits the edit");
}

/// #24476, #25623: an imported PSD type layer keeps Photoshop's pixels until edited, which can sit off our
/// substituted layout. Its visible line, including gaps between its glyphs, wins over a lower line.
/// Beyond the visible line ends lower text still wins and an invisible shifted layout cannot steal clicks.
#[test]
fn a_click_on_imported_upper_layers_visible_line_edits_the_upper_layer() {
    use photocraft_color::PixelFormat;
    use photocraft_doc::LayerContent;
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    let mut app = app();
    let lower = text(&mut app, "Shadow line under the imported words", 60.0, 200.0);
    let [lx0, ly0, lx1, ly1] = line_box(&mut app, lower, 0);
    let upper = text(&mut app, "Imported", 60.0, 120.0);
    let [ux0, uy0, ux1, uy1] = line_box(&mut app, upper, 0);
    assert!(uy1 < ly0, "the upper layer's substituted layout sits above the lower line");

    // Place another lower layer where the upper layer's invisible substituted layout sits.
    let under_layout = text(&mut app, "Under layout", 60.0, 120.0);
    app.run("layer.arrange.sendBackward", json!({"layer": under_layout.0})).unwrap();

    // Give `upper` two file-sourced ink blocks spanning part of the lower layer's line, with a clear gap.
    let at = |f: f64| (lx0 + f * (lx1 - lx0)).round() as i32;
    let mid_x = at(0.5);
    let ink_rect = Rect::new(at(0.15), ly0.floor() as i32, at(0.4), ly1.ceil() as i32);
    let far_rect = Rect::new(at(0.6), ly0.floor() as i32, at(0.75), ly1.ceil() as i32);
    app.session
        .edit("imported pixels", |doc, _| {
            let LayerContent::Text(t) = &mut doc.layer_mut(upper).unwrap().content else { panic!("text") };
            let mut surf = Surface::new(PixelFormat::RGBA8);
            surf.fill_rect(ink_rect, &[1.0, 1.0, 1.0, 1.0]);
            surf.fill_rect(far_rect, &[1.0, 1.0, 1.0, 1.0]);
            t.cache = Some(surf);
            t.cache_from_file = Some(true);
            Ok(())
        })
        .unwrap();

    let ink_pt = (f64::from(ink_rect.x0 + ink_rect.x1) / 2.0, f64::from(ink_rect.y0 + ink_rect.y1) / 2.0);
    assert!(ink_pt.0 > lx0 && ink_pt.0 < lx1 && ink_pt.1 > ly0 && ink_pt.1 < ly1, "ink sits on the lower line");
    assert_eq!(hit_layer(&mut app, ink_pt.0, ink_pt.1), Some(upper), "visible pixels of the imported upper layer win");

    // The clear gap within the upper line band belongs to that line.
    let gap_pt = (f64::from(mid_x), f64::from(ink_rect.y0 + ink_rect.y1) / 2.0);
    assert!(gap_pt.0 > f64::from(ink_rect.x1) && gap_pt.0 < f64::from(far_rect.x0), "gap is clear inside upper shown_bounds on lower line");
    assert_eq!(hit_layer(&mut app, gap_pt.0, gap_pt.1), Some(upper), "clear gap in the upper visible line belongs to it");

    // `type.hitTest` names the layer the Type tool picks.
    let named = |app: &mut PhotocraftApp, (x, y): (f64, f64)| app.run("type.hitTest", json!({"x": x, "y": y})).unwrap()["layer"].as_u64().map(LayerId);
    assert_eq!(named(&mut app, ink_pt), Some(upper), "type.hitTest on the visible pixels");
    assert_eq!(named(&mut app, gap_pt), Some(upper), "type.hitTest in the clear gap");

    // With `lower` open for editing, the upper line commits the edit, while space beyond its end stays with the edit.
    let clear_pt = (f64::from(at(0.9)), gap_pt.1);
    assert_eq!(named(&mut app, clear_pt), Some(lower), "type.hitTest beyond the visible line end");
    app.ui.panels.context_task_bar = false;
    click(&mut app, clear_pt.0, clear_pt.1, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower));
    let regions = super::layout::claimed_regions(&mut app);
    assert!(regions.iter().any(|r| inside(r, ink_pt.0, ink_pt.1)), "the upper pixels on the edited line commit the edit");
    assert!(regions.iter().any(|r| inside(r, gap_pt.0, gap_pt.1)), "the upper line gap commits the lower edit");
    let reach = app.tool_reach().ceil();
    assert!(
        clear_pt.0 - f64::from(far_rect.x1) > 3.0 * reach,
        "the point is beyond the line by more than the pointer's reach: {clear_pt:?} {far_rect:?} {reach}"
    );
    assert_eq!(hit_layer(&mut app, clear_pt.0, clear_pt.1), Some(lower));
    assert!(!regions.iter().any(|r| inside(r, clear_pt.0, clear_pt.1)), "beyond the upper line end the lower edit keeps the press");
    super::commit(&mut app);

    // On `upper`'s shifted substituted layout where `upper` draws no pixels: `under_layout` wins.
    let shifted_pt = ((ux0 + ux1) / 2.0, (uy0 + uy1) / 2.0);
    assert_eq!(hit_layer(&mut app, shifted_pt.0, shifted_pt.1), Some(under_layout), "invisible shifted layout does not steal clicks");

    // With `under_layout` open for editing, `upper`'s invisible shifted layout does not commit it.
    click(&mut app, shifted_pt.0, shifted_pt.1, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(under_layout));
    let regions = super::layout::claimed_regions(&mut app);
    assert!(!regions.iter().any(|r| inside(r, shifted_pt.0, shifted_pt.1)), "shifted layout does not claim the edited lower line");
    super::commit(&mut app);

    // A real click between the upper glyphs opens `upper` for editing.
    assert_eq!(clicked(&mut app, gap_pt.0, gap_pt.1), Some(upper));
}

/// #24476: with the lower text open for editing, a press on the visible pixels of an imported layer above, over the
/// edited line, is the Type tool's press that switches to the imported layer, as the hover and a click with no edit
/// open find it; the edit does not keep it.
#[test]
fn with_the_lower_text_open_a_press_on_an_imported_upper_layers_pixels_over_its_line_switches() {
    use photocraft_color::PixelFormat;
    use photocraft_doc::LayerContent;
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    let mut app = app();
    let lower = text(&mut app, "Shadow line", 60.0, 200.0);
    let [lx0, ly0, lx1, ly1] = line_box(&mut app, lower, 0);
    let upper = text(&mut app, "Imported", 60.0, 120.0);
    let mid_x = ((lx0 + lx1) / 2.0).round() as i32;
    let ink_rect = Rect::new(lx0.floor() as i32, ly0.floor() as i32, mid_x - 8, ly1.ceil() as i32);
    // A second visible line, a line's height further down, that reaches past the lower line's end (#25623).
    let below = ink_rect.y1 + ink_rect.height() as i32;
    let far_rect = Rect::new(ink_rect.x0, below, lx1.ceil() as i32 + 24, below + ink_rect.height() as i32);
    app.session
        .edit("imported pixels", |doc, _| {
            let LayerContent::Text(t) = &mut doc.layer_mut(upper).unwrap().content else { panic!("text") };
            let mut surf = Surface::new(PixelFormat::RGBA8);
            surf.fill_rect(ink_rect, &[1.0, 1.0, 1.0, 1.0]);
            surf.fill_rect(far_rect, &[1.0, 1.0, 1.0, 1.0]);
            t.cache = Some(surf);
            t.cache_from_file = Some(true);
            Ok(())
        })
        .unwrap();

    let ink_pt = (f64::from(ink_rect.x0 + ink_rect.x1) / 2.0, f64::from(ink_rect.y0 + ink_rect.y1) / 2.0);
    assert_eq!(hit_layer(&mut app, ink_pt.0, ink_pt.1), Some(upper), "no edit open: the imported layer's pixels win");

    // Open the lower layer in the clear part of the imported layer's bounds beyond its line's end, then press on the
    // imported layer's ink over the lower line. No task bar covers the clear part.
    app.ui.panels.context_task_bar = false;
    let gap_pt = (f64::from(mid_x + 4), ink_pt.1);
    click(&mut app, gap_pt.0, gap_pt.1, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(lower));
    let regions = super::layout::claimed_regions(&mut app);
    assert!(regions.iter().any(|r| inside(r, ink_pt.0, ink_pt.1)), "the imported layer's visible pixels claim the press");
    super::commit(&mut app);
}

/// #24476: imported type whose layout agrees with its shown pixels (the font is installed) keeps its line boxes: a
/// click between its letters, where no ink sits, still edits it, not a lower text whose line is under the gap.
#[test]
fn a_click_between_the_letters_of_aligned_imported_text_edits_the_imported_layer() {
    use photocraft_color::PixelFormat;
    use photocraft_doc::LayerContent;
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    let mut app = app();
    let upper = text(&mut app, "Aligned words", 60.0, 120.0);
    let [x0, y0, x1, y1] = line_box(&mut app, upper, 0);
    // A lower copy shifted right, so its line lies under the middle of the upper line's box.
    let lower = text(&mut app, "Aligned words", 60.0 + (x1 - x0) * 0.3, 120.0);
    app.run("layer.arrange.sendBackward", json!({"layer": lower.0})).unwrap();

    // Ink at both ends of the line box with a clear gap between, as the glyphs of the layout leave.
    let (left, right) = (Rect::new(x0.floor() as i32, y0.floor() as i32, (x0 + (x1 - x0) * 0.3) as i32, y1.ceil() as i32), {
        Rect::new((x0 + (x1 - x0) * 0.7) as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32)
    });
    let [lx0, _, lx1, _] = line_box(&mut app, lower, 0);
    let gap = (x0 + (x1 - x0) * 0.5, (y0 + y1) / 2.0);
    assert!(gap.0 > f64::from(left.x1) && gap.0 < f64::from(right.x0), "the point is in the gap between the ink");
    assert!(gap.0 > lx0 && gap.0 < lx1, "the lower line lies under the gap");

    // The same shown pixels, then with clear pixels that keep a colour (as a file can) reaching four line heights past
    // every side: they show nothing, so the layer is aligned either way.
    let pad = (4.0 * (y1 - y0)).ceil() as i32;
    let padded = Rect::new(left.x0 - pad, left.y0 - pad, right.x1 + pad, right.y1 + pad);
    for clear_colour in [false, true] {
        app.session
            .edit("imported pixels", |doc, _| {
                let LayerContent::Text(t) = &mut doc.layer_mut(upper).unwrap().content else { panic!("text") };
                let mut surf = Surface::new(PixelFormat::RGBA8);
                if clear_colour {
                    surf.fill_rect(padded, &[1.0, 1.0, 1.0, 0.0]);
                }
                surf.fill_rect(left, &[1.0, 1.0, 1.0, 1.0]);
                surf.fill_rect(right, &[1.0, 1.0, 1.0, 1.0]);
                t.cache = Some(surf);
                t.cache_from_file = Some(true);
                Ok(())
            })
            .unwrap();
        assert_eq!(hit_layer(&mut app, gap.0, gap.1), Some(upper), "the line box of aligned imported text takes the click ({clear_colour})");
        let named = app.run("type.hitTest", json!({"x": gap.0, "y": gap.1})).unwrap()["layer"].as_u64().map(LayerId);
        assert_eq!(named, Some(upper), "type.hitTest names the aligned imported text ({clear_colour})");
    }
    assert_eq!(clicked(&mut app, gap.0, gap.1), Some(upper));
}

/// #24476: imported type whose file pixels sit off its layout draws nothing on that layout, so the empty layout box is
/// no hit: a click there with no other text near starts new text, `type.hitTest` names no layer, and with another text
/// open for editing a press there stays that edit's.
#[test]
fn the_empty_layout_box_of_imported_type_shown_elsewhere_takes_no_click() {
    use photocraft_color::PixelFormat;
    use photocraft_doc::LayerContent;
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    let mut app = app();
    let slop = 6.0 / f64::from(app.point_zoom());
    let edited = text(&mut app, "Edited words", 60.0, 200.0);
    let [ex0, top, ex1, bottom] = line_box(&mut app, edited, 0);
    // The imported layer's layout ends half a slop above the edited line; its pixels are far to the right.
    let imported = text(&mut app, "Imported", 60.0, 200.0 - (bottom - top) - slop / 2.0);
    let [ix0, iy0, ix1, iy1] = line_box(&mut app, imported, 0);
    let ink = Rect::new((ex1 + 200.0) as i32, top.floor() as i32, (ex1 + 260.0) as i32, bottom.ceil() as i32);
    app.session
        .edit("imported pixels", |doc, _| {
            let LayerContent::Text(t) = &mut doc.layer_mut(imported).unwrap().content else { panic!("text") };
            let mut surf = Surface::new(PixelFormat::RGBA8);
            surf.fill_rect(ink, &[1.0, 1.0, 1.0, 1.0]);
            t.cache = Some(surf);
            t.cache_from_file = Some(true);
            Ok(())
        })
        .unwrap();

    let ink_pt = (f64::from(ink.x0 + ink.x1) / 2.0, f64::from(ink.y0 + ink.y1) / 2.0);
    assert_eq!(hit_layer(&mut app, ink_pt.0, ink_pt.1), Some(imported), "the shown pixels are its hit");
    let empty = ((ix0 + ix1) / 2.0, (iy0 + iy1) / 2.0);
    assert!(top - empty.1 > slop && empty.0 > ex0 && empty.0 < ex1, "the point is above the edited line, beyond its slop");
    assert_eq!(hit_layer(&mut app, empty.0, empty.1), None, "the empty layout box takes no click");
    assert!(app.run("type.hitTest", json!({"x": empty.0, "y": empty.1})).is_err(), "type.hitTest finds no layer there");

    click(&mut app, (ex0 + ex1) / 2.0, (top + bottom) / 2.0, Modifiers::NONE);
    assert_eq!(app.ui.text_edit.as_ref().map(|ed| LayerId(ed.layer)), Some(edited));
    let regions = super::layout::claimed_regions(&mut app);
    assert!(!regions.iter().any(|r| inside(r, empty.0, empty.1)), "the empty layout box does not commit the edit");
    super::commit(&mut app);
}
