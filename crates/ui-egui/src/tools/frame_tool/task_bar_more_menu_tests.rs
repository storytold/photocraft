//! The frame bar's ⋯ menu (#19679): More Properties first, then Hide bar, Reset bar position and Pin bar position, as
//! measured in the reference for an empty and a filled frame. More Properties brings the Properties panel forward on
//! the frame, through `window.panel.properties`.

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::{Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 document with a red pixel layer, an empty frame and a frame holding the red layer, with the filled
/// frame (`filled`) or the empty one alone selected.
fn harness(filled: bool) -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let content = app
        .session
        .edit("Red", |doc, active| {
            let mut red = Layer::raster("Red", doc.pixel_format());
            red.surface_mut().unwrap().fill_rect(Rect::new(100, 100, 400, 300), &[1., 0., 0., 1.]);
            let id = red.id;
            doc.layers.push(red);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    let empty = app.run("layer.new.frame", json!({"x": 450, "y": 100, "width": 250, "height": 200})).unwrap();
    let full = app.run("layer.new.frame", json!({"x": 80, "y": 320, "width": 300, "height": 220, "layer": content.0})).unwrap();
    let frame = LayerId(if filled { &full } else { &empty }["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": frame.0})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [400.0, 300.0];
    v.clear_pending();
    h.run_steps(4);
    (h, frame)
}

fn open_more(h: &mut AppHarness) {
    h.get_by_label("More options").click();
    h.run_steps(3);
}

fn top(h: &AppHarness, label: &str) -> f32 {
    h.query_by_label(label).unwrap_or_else(|| panic!("the menu has {label}")).rect().min.y
}

#[test]
fn the_more_menu_starts_with_more_properties_then_hide_reset_pin() {
    for filled in [false, true] {
        let (mut h, _) = harness(filled);
        open_more(&mut h);
        let order = ["More Properties", "Hide bar", "Reset bar position", "Pin bar position"];
        let ys: Vec<f32> = order.iter().map(|label| top(&h, label)).collect();
        assert!(ys.windows(2).all(|w| w[0] < w[1]), "filled {filled}: top to bottom {order:?}: {ys:?}");
    }
}

#[test]
fn more_properties_brings_the_properties_panel_forward_on_the_frame() {
    for filled in [false, true] {
        let (mut h, frame) = harness(filled);
        crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
        assert!(!crate::panel_docking::is_front(h.state(), "properties"), "filled {filled}: Properties starts closed");
        open_more(&mut h);
        h.get_by_label("More Properties").click();
        h.run_steps(4);
        let app = h.state();
        assert!(crate::panel_docking::is_front(app, "properties"), "filled {filled}: Properties comes forward");
        assert_eq!(app.session.active().unwrap().active_layer, Some(frame), "filled {filled}: on the frame");
        assert!(app.ui.panels.context_task_bar, "filled {filled}: the bar is not hidden");
    }
}
