//! #14251: Edit › Content-Aware Fill is unavailable on a hidden layer and in Indexed Color (a layer
//! locked on its own keeps it available, #23469). 16-bit, Grayscale and RGB documents keep filling;
//! Delete and Fill Selection keeps today's rules.

use serde_json::{Value, json};

use crate::Session;

const CAF: &str = "edit.contentAwareFill";

/// A 48 × 32 document of `new` with a striped pixel layer "Paint" and a selection over its middle.
fn session(new: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", new).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    // Vertical stripes written directly: `edit.fill` belongs to another engine crate.
    s.edit("stripes", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let mut px = vec![0.4f32; surf.channels()];
        *px.last_mut().unwrap() = 1.0;
        for x in (0..48).step_by(8) {
            for dx in 0..4 {
                for y in 0..32 {
                    surf.write_pixel(x + dx, y, &px);
                }
            }
        }
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 18, "y": 10, "width": 10, "height": 10})).unwrap();
    s
}

fn rgb() -> Session {
    session(json!({"width": 48, "height": 32, "background": "white"}))
}

/// The History length and the active layer's pixels over the selection, to tell that nothing changed.
fn state(s: &Session) -> (usize, Vec<[f32; 4]>) {
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let px = layer.surface().map(|sf| (10..20).flat_map(|y| (18..28).map(move |x| sf.rgba(x, y))).collect()).unwrap_or_default();
    (st.history.past_len(), px)
}

#[test]
fn a_hidden_layer_greys_it_and_running_it_changes_nothing() {
    let mut s = rgb();
    s.execute("layer.setProps", json!({"layer": "Paint", "visible": false})).unwrap();
    assert!(!s.is_enabled(CAF));
    let before = state(&s);
    assert!(s.execute(CAF, json!({})).is_err());
    assert_eq!(state(&s), before);
}

#[test]
fn an_indexed_color_document_greys_it() {
    let mut s = rgb();
    s.execute("layer.flattenImage", json!({})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    s.execute("select.rect", json!({"x": 18, "y": 10, "width": 10, "height": 10})).unwrap();
    assert!(!s.is_enabled(CAF));
}

#[test]
fn sixteen_bit_grayscale_and_rgb_documents_still_fill() {
    for new in [
        json!({"width": 48, "height": 32, "background": "white"}),
        json!({"width": 48, "height": 32, "background": "white", "depth": 16}),
        json!({"width": 48, "height": 32, "background": "white", "mode": "grayscale"}),
    ] {
        let mut s = session(new.clone());
        assert!(s.is_enabled(CAF), "{new}");
        let before = state(&s).0;
        s.execute(CAF, json!({})).unwrap();
        assert_eq!(state(&s).0, before + 1, "{new}: one History state");
    }
}

#[test]
fn delete_and_fill_selection_keeps_todays_rules() {
    let mut s = rgb();
    s.execute("layer.setProps", json!({"layer": "Paint", "visible": false})).unwrap();
    assert!(s.is_enabled("edit.deleteAndFillSelection"), "a hidden layer: as today");
    s.execute("layer.setProps", json!({"layer": "Paint", "visible": true})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(!s.is_enabled("edit.deleteAndFillSelection"), "Lock All: as today");
}
