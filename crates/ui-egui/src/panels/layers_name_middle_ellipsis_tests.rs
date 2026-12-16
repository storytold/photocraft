//! #19638: in the real Layers panel a layer or group name wider than its row is shortened in the middle, on one line,
//! so its first and last characters both stay visible (the reference application's look); a name that fits is shown
//! whole, and the stored name and the inline rename field keep the full name.

use egui::accesskit::Role;
use egui::{Rect, Shape};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id, row};

/// The ellipsis a shortened label shows.
const ELLIPSIS: char = '\u{2026}';

/// A name that fits any row.
const FITS: &str = "Fits";

/// A pixel layer's name far wider than its row; its start and end differ from the run between them.
fn long_layer() -> String {
    format!("Top{}End", "n".repeat(300))
}

/// A group's name far wider than its row; its start and end differ from the run between them.
fn long_group() -> String {
    format!("Lid{}Low", "u".repeat(300))
}

/// A 200 x 100 document with a layer named [`FITS`], a group named [`long_group`] holding a layer, and, on top and
/// active, a layer named [`long_layer`].
fn panel() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({"name": FITS})).unwrap();
    let inside = s.execute("layer.new.layer", json!({"name": "Inside"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.new.groupFromLayers", json!({"layer": inside, "name": long_group()})).unwrap();
    s.execute("layer.new.layer", json!({"name": long_layer()})).unwrap();
    harness(s)
}

/// The texts the last pass painted inside `at` (nested shapes too), each with its line count and bounds.
fn texts_in(h: &H, at: Rect) -> Vec<(String, usize, Rect)> {
    fn walk(shape: &Shape, at: Rect, out: &mut Vec<(String, usize, Rect)>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, at, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| walk(&clipped.shape, at, out)),
            Shape::Text(text) => {
                let bounds = shape.visual_bounding_rect();
                if at.contains(bounds.center()) {
                    out.push((text.galley.job.text.clone(), text.galley.rows.len(), bounds));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| walk(&clipped.shape, at, &mut out));
    out
}

/// The label the row of `name` shows: the painted text on that row that starts as `name` does.
fn shown(h: &H, name: &str) -> (String, usize, Rect, Rect) {
    let at = row(h, name);
    let start: String = name.chars().take(3).collect();
    let texts = texts_in(h, at);
    let (text, lines, bounds) =
        texts.iter().find(|(text, _, _)| text.starts_with(&start)).cloned().unwrap_or_else(|| panic!("no label starting {start:?} on its row: {texts:?}"));
    (text, lines, bounds, at)
}

/// The last three characters of `name`.
fn last_three(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    chars[chars.len() - 3..].iter().collect()
}

#[test]
fn a_layer_or_group_name_wider_than_its_row_keeps_its_start_and_end_around_an_ellipsis() {
    let h = panel();
    for name in [long_layer(), long_group()] {
        let (text, lines, bounds, at) = shown(&h, &name);
        assert!(text.contains(ELLIPSIS), "{name:.12}: the row shortens the name with an ellipsis: {text:?}");
        assert!(text.chars().count() < name.chars().count(), "{name:.12}: the shown label is shorter than the name: {text:?}");
        assert!(text.ends_with(&last_three(&name)), "{name:.12}: the shortened label keeps the name's end: {text:?}");
        let ellipsis = text.find(ELLIPSIS).unwrap_or_default();
        assert!(ellipsis > 0 && ellipsis < text.len() - ELLIPSIS.len_utf8(), "{name:.12}: the ellipsis stands between start and end: {text:?}");
        assert_eq!(lines, 1, "{name:.12}: the shortened label is one line: {text:?}");
        assert!(at.expand(0.5).contains_rect(bounds), "{name:.12}: the label {bounds:?} fits its row {at:?}");
        let stored = h.state().session.active().unwrap().doc.layer(layer_id(h.state(), &name)).unwrap().name.clone();
        assert_eq!(stored, name, "the stored name stays whole");
    }
}

#[test]
fn a_name_that_fits_its_row_is_shown_whole() {
    let h = panel();
    let texts = texts_in(&h, row(&h, FITS));
    assert!(texts.iter().any(|(text, lines, _)| text == FITS && *lines == 1), "the row shows the whole name: {texts:?}");
    assert!(texts.iter().all(|(text, _, _)| !text.contains(ELLIPSIS)), "a name that fits has no ellipsis: {texts:?}");
}

#[test]
fn rename_layer_edits_the_full_name_not_the_shortened_one() {
    let mut h = panel();
    let name = long_layer();
    let id = layer_id(h.state(), &name);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "layer.renameLayer", json!({"layer": id.0})).unwrap();
    h.run_steps(4);
    let values: Vec<String> = h.query_all_by_role(Role::TextInput).filter_map(|node| node.accesskit_node().value().map(|value| value.to_string())).collect();
    assert!(values.contains(&name), "the rename field holds the whole name: {values:?}");
    assert!(values.iter().all(|value| !value.contains(ELLIPSIS)), "no field holds the shortened label: {values:?}");
}
