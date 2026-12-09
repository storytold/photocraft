//! #22233: after Remove Background targets the mask it adds, a click on the layer's own thumbnail
//! targets the layer's pixels, with no other layer clicked first; and again after the mask
//! thumbnail is clicked.

use craft::layers::ui::tree::LayerPart;
use egui::Modifiers;
use egui_kittest::Harness;
use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{click, thumb};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with `s` open and the Layers panel showing.
fn harness(s: Session) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    let ctx = h.ctx.clone();
    let (r, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color", "properties", "history", "navigator"]}}));
    crate::control::handle(h.state_mut(), &ctx, &r);
    h.run_steps(8);
    h
}

/// An opaque "Photo" layer, white with a red rectangle for Remove Background to find.
fn photo() -> Session {
    let (w, h) = (200, 150);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Photo"})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let red = (50..130).contains(&x) && (40..110).contains(&y);
                data.extend_from_slice(&if red { [1.0, 0.0, 0.0, 1.0] } else { [1.0, 1.0, 1.0, 1.0] });
            }
        }
        surface.write_region(Rect::new(0, 0, w as i32, h as i32), &data);
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn a_click_on_the_layer_thumbnail_targets_its_pixels_after_its_mask() {
    let mut h = harness(photo());
    h.state_mut().run("layer.removeBackground", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"), "Remove Background targets the new mask");

    let at = thumb(&h, "Photo", LayerPart::Pixels).center();
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(crate::canvas::paint_target(h.state()), json!("pixels"), "the layer's thumbnail takes the target from the mask");

    let at = thumb(&h, "Photo", LayerPart::LayerMask).center();
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"));
    let at = thumb(&h, "Photo", LayerPart::Pixels).center();
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(crate::canvas::paint_target(h.state()), json!("pixels"), "and again after the mask thumbnail is clicked");
}
