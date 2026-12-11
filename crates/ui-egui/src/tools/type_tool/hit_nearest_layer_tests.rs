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
