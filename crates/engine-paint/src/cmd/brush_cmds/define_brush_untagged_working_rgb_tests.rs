//! #21125: an untagged RGB document's brush tip reads its colours in Color Settings' working RGB,
//! the same space Image > Mode > Grayscale uses, not in a fixed sRGB.

use super::{Session, TipShape, json};

fn untagged_green(working_rgb: &str) -> Session {
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"workingRgb": working_rgb})).unwrap();
    s.execute("file.new", json!({"width": 40, "height": 40, "depth": 32, "background": "#ffffff", "profile": "none"})).unwrap();
    assert!(s.active().unwrap().doc.icc_profile.is_none(), "the fixture must stay untagged");
    s.edit("Green square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 30, 30), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

fn tip_density(working_rgb: &str, command: &str) -> f32 {
    let mut s = untagged_green(working_rgb);
    s.execute(command, json!({"name": "Untagged"})).unwrap();
    let TipShape::Sampled(tip) = &*s.tools.brush.tip else { panic!("expected a sampled tip") };
    tip.get(10, 10)
}

fn converted_density(working_rgb: &str) -> f32 {
    let mut s = untagged_green(working_rgb);
    s.execute("image.mode.grayscale", json!({})).unwrap();
    let st = s.active().unwrap();
    1.0 - st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(20, 20)[0]
}

#[test]
fn untagged_tip_density_matches_mode_grayscale_under_a_non_srgb_working_rgb() {
    for command in ["brush.defineFromSelection", "edit.defineBrushPreset"] {
        let wide = tip_density("rec2020", command);
        assert!((wide - converted_density("rec2020")).abs() <= 0.002, "{command}: tip {wide}");
        // The fixture must tell the working spaces apart, or the comparison proves nothing.
        assert!((wide - tip_density(craft_cms::Builtin::Srgb.id(), command)).abs() > 0.01, "{command}");
    }
}
