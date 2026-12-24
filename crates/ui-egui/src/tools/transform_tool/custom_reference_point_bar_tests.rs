//! The options bar while Free Transform's reference point is placed by hand: the 3x3 grid shows no place and the
//! relative-position button is greyed (#28333).

use egui::accesskit::{Role, Toggled};
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{click, drag};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const RELATIVE: &str = "Use relative positioning for reference point";
const CELLS: [&str; 9] = ["Top left", "Top", "Top right", "Left", "Center", "Right", "Bottom left", "Bottom", "Bottom right"];

/// Free Transform open on a 100 x 80 shape at 100,100 with the reference point shown.
fn harness() -> AppHarness {
    // Wide enough that the options bar shows all its fields.
    let mut h = Harness::builder().with_size(vec2(2400.0, 1000.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 100, 80], "fill": "#ff0000"})).unwrap();
        app.run("prefs.set", json!({"path": "tools.showReferencePoint", "value": true})).unwrap();
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(8);
    h
}

/// The grid's cells that assistive technology hears as picked.
fn picked(h: &AppHarness) -> Vec<&'static str> {
    let on = |label: &&'static str| {
        let node = h.get_by_role_and_label(Role::RadioButton, label);
        let node = node.accesskit_node();
        node.is_selected() == Some(true) || node.toggled() == Some(Toggled::True)
    };
    CELLS.into_iter().filter(on).collect()
}

fn relative_greyed(h: &AppHarness) -> bool {
    h.get_by_label(RELATIVE).accesskit_node().is_disabled()
}

fn alt_click(h: &mut AppHarness, at: [f64; 2]) {
    let at = crate::canvas::testing::to_screen(h.state(), at);
    click(h, at, Modifiers::ALT);
}

fn pivot(h: &AppHarness) -> [f64; 2] {
    let p = h.state().ui.transform.as_ref().expect("Free Transform stays open").session.pivot();
    [p.x, p.y]
}

#[test]
fn a_point_placed_by_hand_lights_no_cell_and_greys_the_relative_button_until_a_cell_is_clicked() {
    let mut h = harness();
    assert_eq!(picked(&h), ["Center"]);
    assert!(!relative_greyed(&h));

    alt_click(&mut h, [130.0, 120.0]);
    let [x, y] = pivot(&h);
    assert!((x - 130.0).abs() < 1.0 && (y - 120.0).abs() < 1.0, "the Alt-click places the point: {x}, {y}");
    assert_eq!(picked(&h), [""; 0]);
    assert!(relative_greyed(&h));

    for cell in ["Center", "Top left"] {
        alt_click(&mut h, [130.0, 120.0]);
        assert!(relative_greyed(&h), "before {cell}");
        let at = h.get_by_role_and_label(Role::RadioButton, cell).rect().center();
        click(&mut h, at, Modifiers::NONE);
        assert_eq!(picked(&h), [cell]);
        assert!(!relative_greyed(&h), "after {cell}");
    }
    assert_eq!(pivot(&h), [100.0, 100.0], "the top left cell puts the point on that corner");
}

/// A shape's box rounds to whole pixels after a proportional drag; the centred point goes with it, so its cell stays lit.
#[test]
fn a_scaled_shape_keeps_the_centre_cell() {
    let mut h = harness();
    let from = crate::canvas::testing::to_screen(h.state(), [200.0, 180.0]);
    let to = crate::canvas::testing::to_screen(h.state(), [231.3, 197.4]);
    drag(&mut h, from, to, Modifiers::NONE);
    let session = &h.state().ui.transform.as_ref().expect("Free Transform stays open").session;
    let corner = session.state().quad[2];
    assert!(corner.x > 215.0 && corner.x.fract() == 0.0 && corner.y.fract() == 0.0, "scaled onto whole pixels: {corner:?}");
    assert_eq!(picked(&h), ["Center"]);
    assert!(!relative_greyed(&h));
}
