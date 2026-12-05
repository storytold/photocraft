//! A hidden layer's eye cell in the real Layers panel (#20350): the cell keeps its toggle's role, name and off state,
//! and a click on its box shows the layer again. How the box paints (an empty square, no icon, also under the
//! pointer) is craft-layers' `panel_eye` test.

use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::click;

type H = Harness<'static, Box<PhotocraftApp>>;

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

/// "Hidden" (eye off) over "Shown" over the Background; "Hidden" active.
fn stack() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Shown"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap();
    s.execute("layer.hideLayers", json!({})).unwrap();
    s
}

fn visible(h: &H, name: &str) -> bool {
    h.state().session.active().unwrap().doc.layers.iter().find(|l| l.name == name).unwrap().visible
}

fn eye_state(h: &H, row: &str) -> Option<Toggled> {
    h.get_by_label(&format!("Visibility {row}")).accesskit_node().toggled()
}

/// The hidden layer's eye cell reads as an off toggle named after its row, the visible layer's as on; a click on the
/// box shows the layer again and the cell turns on.
#[test]
fn a_hidden_layers_eye_box_stays_a_toggle_that_shows_it_again() {
    let mut h = harness(stack());
    assert!(!visible(&h, "Hidden"));
    assert_eq!(eye_state(&h, "Hidden"), Some(Toggled::False), "the box is an off toggle");
    assert_eq!(eye_state(&h, "Shown"), Some(Toggled::True));

    let hidden = h.get_by_label("Visibility Hidden").rect();
    click(&mut h, hidden.center(), egui::Modifiers::NONE);
    assert!(visible(&h, "Hidden"), "a click on the box shows the layer again");
    assert_eq!(eye_state(&h, "Hidden"), Some(Toggled::True));
}
