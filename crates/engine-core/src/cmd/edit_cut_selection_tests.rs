//! #29616: Edit › Cut on a pixel layer or the Background drops the selection in the same step that removes the
//! pixels, as in the reference application. Clear keeps it, and so does Cut on a mask, a channel or in Quick Mask
//! (not measured).

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const SELECTED: Rect = Rect::new(4, 4, 12, 12);

/// A white Background, with a red pixel layer above it if `layer`, and [`SELECTED`] selected.
fn session(layer: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.tools.background = [0.0, 0.0, 1.0, 1.0];
    if layer {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("Paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 32, 32), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    }
    select(&mut s);
    s
}

fn select(s: &mut Session) {
    s.execute("select.rect", json!({"x": SELECTED.x0, "y": SELECTED.y0, "width": SELECTED.width(), "height": SELECTED.height()})).unwrap();
}

fn selected(s: &Session) -> Option<Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

fn pixel(s: &Session) -> [f32; 4] {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(8, 8)
}

#[test]
fn cut_deselects_in_the_step_that_removes_the_pixels() {
    for layer in [true, false] {
        let mut s = session(layer);
        let (before, steps) = (pixel(&s), s.active().unwrap().history.past_len());
        s.execute("edit.cut", json!({})).unwrap();
        assert_ne!(pixel(&s), before, "layer {layer}: the pixels are cut");
        assert_eq!(selected(&s), None, "layer {layer}: deselected");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "layer {layer}: one step");
        assert!(s.undo());
        assert_eq!((pixel(&s), selected(&s)), (before, Some(SELECTED)), "layer {layer}: one undo restores both");
    }
}

#[test]
fn clear_and_cut_on_a_mask_or_channel_keep_the_selection() {
    // Setup command, the command under test and its parameters.
    let cases: [(&str, Value, &str, Value); 7] = [
        ("", json!({}), "edit.clear", json!({})),
        ("layer.layerMask.revealAll", json!({}), "edit.cut", json!({"target": "mask"})),
        ("channel.target", json!({"channel": "red"}), "edit.cut", json!({})),
        ("channel.target", json!({"colors": [0, 1]}), "edit.cut", json!({})),
        ("", json!({}), "edit.cut", json!({"target": {"color": 0}})),
        ("channel.new", json!({"fill": "white"}), "edit.cut", json!({"target": {"channel": 0}})),
        ("select.editInQuickMaskMode", json!({"on": true}), "edit.cut", json!({})),
    ];
    for (setup, setup_params, command, params) in cases {
        let mut s = session(true);
        s.execute("select.deselect", json!({})).unwrap();
        if !setup.is_empty() {
            s.execute(setup, setup_params).unwrap();
        }
        select(&mut s);
        let steps = s.active().unwrap().history.past_len();
        s.execute(command, params.clone()).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{setup} {command} {params}: edits");
        assert_eq!(selected(&s), Some(SELECTED), "{setup} {command} {params}: keeps the selection");
    }
}
