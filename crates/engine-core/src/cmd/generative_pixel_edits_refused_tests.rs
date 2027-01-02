//! #28186: commands that overwrite a layer's pixels directly (Content-Aware Fill in place, Delete and Fill Selection,
//! Fill Path, Stroke Path, Vanishing Point onto the layer, Equalize, and Float) refuse a generative layer so its shown
//! pixels cannot diverge from `generative.variations`.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::*;

fn generative_layer(s: &mut Session) -> LayerId {
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Generative Fill", |doc, _| {
        let layer = doc.layer_mut(id).unwrap();
        let surface = layer.surface_mut().unwrap();
        let fmt = surface.format();
        surface.fill_rect(Rect::new(0, 0, 100, 80), &photocraft_raster::from_rgba(&fmt, [0.2, 0.4, 0.6, 1.0]));
        surface.fill_rect(Rect::new(20, 20, 60, 50), &photocraft_raster::from_rgba(&fmt, [0.8, 0.2, 0.2, 1.0]));
        let shown = surface.clone();
        let mut alt = surface.clone();
        alt.fill_rect(Rect::new(0, 0, 100, 80), &photocraft_raster::from_rgba(&fmt, [0.1, 0.7, 0.3, 1.0]));
        layer.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("a cloud", vec![shown, alt])));
        doc.work_path = Some(photocraft_doc::Path::new(vec![photocraft_doc::Subpath::polygon(&[(10.0, 10.0), (50.0, 10.0), (50.0, 40.0), (10.0, 40.0)])]));
        Ok(())
    })
    .unwrap();
    id
}

#[test]
fn fill_path_vp_equalize_and_float_refuse_a_generative_layer() {
    let mut s = crate::session();
    let id = generative_layer(&mut s);

    // Rectangular selection for CAF, Equalize, and Float (work path already set above).
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 30, "height": 20})).unwrap();

    let snapshot = |s: &Session| {
        let d = s.active().unwrap();
        (d.doc.layer(id).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 100, 80)), d.history.past_len())
    };
    let before = snapshot(&s);

    assert!(!s.is_enabled("select.float"), "select.float must be disabled on a generative layer");

    let cases: [(&str, Value); 8] = [
        ("edit.contentAwareFill", json!({"sampling": "rectangular"})),
        ("edit.deleteAndFillSelection", json!({})),
        ("path.fill", json!({"color": "#00ff00"})),
        ("path.stroke", json!({"tool": "brush"})),
        ("path.stroke", json!({"tool": "pencil"})),
        (
            "filter.vanishingPoint",
            json!({"planes": [{"corners": [[10, 10], [90, 10], [90, 70], [10, 70]]}], "clone": [{"source": [20, 20], "points": [[60, 40], [70, 40]], "size": 10}]}),
        ),
        ("image.adjustments.equalize", json!({})),
        ("select.float", json!({"dx": 5, "dy": 0})),
    ];

    for (cmd, params) in cases {
        let err = s.execute(cmd, params).expect_err(&format!("{cmd} must refuse a generative layer"));
        assert!(err.to_string().contains("must be rasterized"), "{cmd}: {err}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_none(), "{cmd}: nothing floating");
        assert!(snapshot(&s) == before, "{cmd}: layer pixels and history unchanged");
    }

    // Creating a separate output layer still succeeds without mutating the generative layer.
    s.execute("edit.contentAwareFill", json!({"sampling": "rectangular", "output": "new"})).unwrap();
    let after_caf_layers = s.active().unwrap().doc.layers.len();
    assert!(after_caf_layers >= 3, "CAF output:new adds a new layer");
    s.execute(
        "filter.vanishingPoint",
        json!({"layer": id.0, "newLayer": true, "planes": [{"corners": [[10, 10], [90, 10], [90, 70], [10, 70]]}], "clone": [{"source": [20, 20], "points": [[60, 40], [70, 40]], "size": 10}]}),
    )
    .unwrap();
    assert!(s.active().unwrap().doc.layers.len() > after_caf_layers, "VP newLayer adds a new layer");
    assert_eq!(s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 100, 80)), before.0);

    // Editing a layer mask on a generative layer (with target:"mask") still works and keeps variations intact.
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 30, "height": 20})).unwrap();
    s.execute("image.adjustments.equalize", json!({"target": "mask"})).unwrap();
    s.execute("select.float", json!({"dx": 4, "dy": 0, "target": "mask"})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "mask float still works");
    s.execute("select.drop", json!({})).unwrap();

    // Stored variations were never touched by any refusal or mask edit.
    s.execute("layer.generative.selectVariation", json!({"layer": id.0, "index": 1})).unwrap();
    let alt_surf = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(0, 0);
    assert!((alt_surf[1] - 0.7).abs() < 0.02, "variation 1 stays intact: {alt_surf:?}");
}

#[test]
fn refused_pixel_edits_leave_a_generative_layer_mask_floating() {
    let cases = [
        ("image.adjustments.equalize", json!({"target": "pixels"})),
        ("path.stroke", json!({"tool": "brush", "target": "pixels"})),
        (
            "filter.vanishingPoint",
            json!({"planes": [{"corners": [[10, 10], [90, 10], [90, 70], [10, 70]]}], "clone": [{"source": [20, 20], "points": [[60, 40], [70, 40]], "size": 10}]}),
        ),
        ("edit.deleteAndFillSelection", json!({"target": "pixels"})),
    ];
    for (command, params) in cases {
        let mut s = crate::session();
        let id = generative_layer(&mut s);
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 20, "y": 20, "width": 30, "height": 20})).unwrap();
        s.execute("select.float", json!({"dx": 4, "target": "mask"})).unwrap();
        let before = s.active().unwrap().history.past_len();
        let err = s.execute(command, params).unwrap_err().to_string();
        assert!(err.contains("must be rasterized"), "{command}: {err}");
        let st = s.active().unwrap();
        assert_eq!(st.history.past_len(), before, "{command}: History");
        assert_eq!(crate::float_cmds::floating(st).map(|f| f.offset), Some((4, 0)), "{command}: float");
        assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), Rect::new(20, 20, 50, 40), "{command}: selection");
        assert!(st.doc.layer(id).unwrap().generative.is_some());
    }
}
