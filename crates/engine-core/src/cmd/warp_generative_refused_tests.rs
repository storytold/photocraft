//! #28187: `edit.transform.warp` and `edit.contentAwareScale` refuse a generative layer, as painting does: they would
//! change only the shown pixels, which must stay one of the layer's variations.

use super::*;

#[test]
fn warp_and_seam_scaling_refuse_a_generative_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("fill", |doc, _| {
        let layer = doc.layer_mut(id).unwrap();
        let surface = layer.surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(20, 20, 60, 50), &px);
        let shown = surface.clone();
        layer.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("a cloud", vec![shown])));
        Ok(())
    })
    .unwrap();
    let state = |s: &Session| {
        let d = s.active().unwrap();
        (d.doc.layer(id).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 100, 80)), d.history.past_len())
    };
    let before = state(&s);
    for (cmd, params) in [("edit.transform.warp", json!({"style": "arc", "bend": 50})), ("edit.contentAwareScale", json!({"width": 30}))] {
        let err = s.execute(cmd, params).unwrap_err().to_string();
        assert!(err.contains("must be rasterized"), "{cmd}: {err}");
        assert!(state(&s) == before, "{cmd} changed the layer or added a History step");
    }

    // A refusal leaves a floating selection floating: the drop it ran before the command is undone (#13169).
    let plain = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        let surface = doc.layer_mut(plain).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [0.0, 1.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(20, 20, 60, 50), &px);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 40, "height": 30})).unwrap();
    s.execute("select.float", json!({"dx": 5})).unwrap();
    let before = state(&s);
    for (cmd, params) in
        [("edit.transform.warp", json!({"layer": id.0, "style": "arc", "bend": 50})), ("edit.contentAwareScale", json!({"layer": id.0, "width": 30}))]
    {
        let err = s.execute(cmd, params).unwrap_err().to_string();
        assert!(err.contains("must be rasterized"), "{cmd}: {err}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{cmd} dropped the floating selection");
        assert!(state(&s) == before, "{cmd} changed the layer or added a History step with a floating selection");
    }

    // The same as a background job: the refusal comes before a worker starts, so dispatch puts the float back.
    for (cmd, params) in
        [("edit.transform.warp", json!({"layer": id.0, "style": "arc", "bend": 50})), ("edit.contentAwareScale", json!({"layer": id.0, "width": 30}))]
    {
        let err = match s.start(cmd, params) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("{cmd} started a job on a generative layer"),
        };
        assert!(err.contains("must be rasterized"), "{cmd}: {err}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{cmd} dropped the floating selection");
        assert!(state(&s) == before, "{cmd} changed the layer or added a History step when started as a job");
    }
}
