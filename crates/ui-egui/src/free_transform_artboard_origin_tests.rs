//! #28379: while an artboard is active, X and Y in the options bar of a path's Free Transform count from the artboard's
//! corner. Measured with an artboard at 50,50 and a path box centred at 250,330: X 200, Y 280.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The middle of the saved path's box.
const CENTRE: [f64; 2] = [250.0, 330.0];

/// What is active in the 800 x 600 document when the box opens.
#[derive(Clone, Copy)]
enum Active {
    /// The artboard 50,50-450,400.
    Artboard,
    /// A pixel layer inside that artboard.
    LayerInArtboard,
    /// A pixel layer in a document without an artboard.
    PlainLayer,
}

/// The document with the saved path 200,300-300,360, picked in the Paths panel with Path Selection only, and `tool` in hand.
fn harness(active: Active, tool: Tool) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 200, "y": 300, "width": 100, "height": 60})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        if !matches!(active, Active::PlainLayer) {
            let board = app.run("layer.new.artboardFromLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
            app.run("layer.artboard.set", json!({"layer": board, "rect": [50, 50, 400, 350], "moveContents": false})).unwrap();
            let doc = &app.session.active().unwrap().doc;
            let rect = doc.layer(LayerId(board)).unwrap().artboard().unwrap().rect;
            assert_eq!([rect.x0, rect.y0], [50, 50], "the artboard's corner");
            assert_eq!(doc.artboard_of(layer), Some(LayerId(board)), "the layer is in the artboard");
            let id = if matches!(active, Active::Artboard) { board } else { layer.0 };
            app.run("layer.select", json!({"layer": id})).unwrap();
        }
        let path = json!({"subpaths": [{"closed": true, "knots": [[200, 300], [300, 300], [300, 360], [200, 360]]}]});
        app.run("path.set", json!({"name": "Path 1", "path": path})).unwrap();
        // A path selected in the Paths panel takes the box with any tool (#29673).
        app.ui.selected_path = (tool == Tool::PathSelection).then(|| "Path 1".into());
        app.ui.tool = tool;
        app
    });
    // The Properties panel has position fields of the same names; these tests look at the options bar.
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    let t = h.state().ui.transform.as_ref().expect("Free Transform is open");
    assert_eq!(t.path.is_some(), tool == Tool::PathSelection, "the box is on the path with Path Selection, on the layer with Move");
    assert_eq!(centre(&h), CENTRE, "the box is where the test wants it on the canvas");
    h
}

/// The box's middle on the canvas.
fn centre(h: &AppHarness) -> [f64; 2] {
    let p = h.state().ui.transform.as_ref().unwrap().session.pivot();
    [p.x, p.y]
}

fn field(h: &AppHarness, label: &str) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().numeric_value().unwrap()
}

fn shown(h: &AppHarness) -> [f64; 2] {
    [field(h, "X position"), field(h, "Y position")]
}

fn type_into(h: &mut AppHarness, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

#[test]
fn a_paths_position_reads_and_types_from_the_active_artboards_corner() {
    let mut h = harness(Active::Artboard, Tool::PathSelection);
    assert_eq!(shown(&h), [200.0, 280.0]);
    type_into(&mut h, "X position", "100");
    type_into(&mut h, "Y position", "120");
    assert_eq!(centre(&h), [150.0, 170.0], "the typed position counts from 50,50");
    assert_eq!(shown(&h), [100.0, 120.0], "the fields keep what was typed");
}

#[test]
fn position_counts_from_the_canvas_corner_without_an_active_artboard() {
    for (active, tool, case) in [
        (Active::PlainLayer, Tool::PathSelection, "a path without an artboard"),
        (Active::LayerInArtboard, Tool::PathSelection, "a path while a layer inside the artboard is active"),
        (Active::LayerInArtboard, Tool::Move, "a layer inside the artboard"),
    ] {
        let mut h = harness(active, tool);
        assert_eq!(shown(&h), CENTRE, "{case}");
        type_into(&mut h, "X position", "150");
        assert_eq!(centre(&h), [150.0, CENTRE[1]], "{case}: typed");
    }
}
