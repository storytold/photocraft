//! #12935: the Quick Selection tool's canvas menu lists the reference application's rows, the
//! same two menus as the Object Selection tool (#12866): with a selection, no Distort or
//! Perspective and Delete and Fill Selection after the fills; with none, the layer menu. The
//! marquee, lasso and Patch tools open the same layer menu (#10835).

use egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::tests::{app, harness, labels, open_here, right_click};
use super::{COUNT_MENU, MEASURED_SELECTION_MENU, NO_SELECTION_MENU, rows};
use crate::PhotocraftApp;
use crate::state::Tool;

/// A pixel layer filled red, active, with `select` run first when given.
fn pixel_layer(select: &[(&str, Value)]) -> Box<PhotocraftApp> {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    for (id, params) in select {
        app.run(id, params.clone()).unwrap();
    }
    app.ui.tool = Tool::QuickSelection;
    app
}

/// Right-click the middle of the canvas: the open menu's entries as `ui.inspect` lists them.
fn right_click_entries(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Vec<Value> {
    let center = h.state().last_canvas_rect.center();
    right_click(h, center, Modifiers::NONE);
    let inspected = crate::control::inspect(h.state(), &h.ctx);
    assert_eq!(inspected["canvasToolMenu"]["tool"], json!("QuickSelection"));
    inspected["canvasToolMenu"]["entries"].as_array().cloned().unwrap_or_default()
}

/// The entries' labels, a separator as `None`.
fn shown(entries: &[Value]) -> Vec<Option<String>> {
    entries.iter().map(|e| if e["separator"] == json!(true) { None } else { e["label"].as_str().map(String::from) }).collect()
}

/// The issue's notation: rows joined by " · ", separators written " ― ".
fn menu(spec: &str) -> Vec<Option<String>> {
    spec.split(" ― ")
        .enumerate()
        .flat_map(|(i, group)| (i > 0).then_some(None).into_iter().chain(group.split(" · ").map(|label| Some(label.to_owned()))))
        .collect()
}

#[test]
fn with_a_selection_the_menu_lists_the_reference_rows() {
    let mut h = harness(pixel_layer(&[("select.rect", json!({"x": 4, "y": 4, "width": 24, "height": 24}))]));
    let entries = right_click_entries(&mut h);
    assert_eq!(
        shown(&entries),
        menu(
            "Deselect · Select Inverse · Feather… · Select and Mask… ― Save Selection… · Make Work Path… ― Layer Via Copy · Layer Via Cut · \
             New Layer… ― Free Transform · Transform Selection ― Fill… · Stroke… · Content-Aware Fill… · AI Fill… · Delete and Fill Selection ― \
             Last Filter ― Fade…"
        )
    );
    // A row the menu had before runs its command, as before.
    let before = h.state().session.journal.len();
    h.get_by_label("Select Inverse").click();
    h.run_steps(2);
    assert!(h.state().ui.canvas_tool_menu.is_none());
    assert!(h.state().session.journal[before..].iter().any(|(id, _)| id == "select.inverse"));
}

#[test]
fn with_no_selection_the_menu_lists_the_layer_rows() {
    let mut h = harness(pixel_layer(&[("select.rect", json!({"x": 4, "y": 4, "width": 24, "height": 24})), ("select.deselect", json!({}))]));
    let entries = right_click_entries(&mut h);
    assert_eq!(
        shown(&entries),
        menu(
            "Blending Options… ― Duplicate Layer… · Delete Layer · Group from Layers… ― Convert to Smart Object · Convert to Layers ― \
             Rasterize Layer · Rasterize Layer Style ― Free Transform ― Color Range… · Load Selection… · Reselect"
        )
    );
    // Over a plain pixel layer these have nothing to act on and grey out.
    for label in ["Convert to Layers", "Rasterize Layer", "Rasterize Layer Style"] {
        let entry = entries.iter().find(|e| e["label"] == json!(label));
        assert_eq!(entry.map(|e| &e["enabled"]), Some(&json!(false)), "{label} is greyed out");
    }
    h.get_by_label("Reselect").click();
    h.run_steps(2);
    assert!(h.state().ui.canvas_tool_menu.is_none());
    assert!(h.state().session.active().unwrap().doc.selection.is_some(), "Reselect brings the selection back");
    assert_eq!(h.state().session.journal.last().map(|(id, _)| id.as_str()), Some("select.reselect"));
}

#[test]
fn every_quick_selection_row_runs_a_known_command() {
    let mut app = pixel_layer(&[]);
    let items = crate::menus::menu_rows(&app);
    // Selected first, then deselected.
    for id in ["select.all", "select.deselect"] {
        app.run(id, json!({})).unwrap();
        assert!(open_here(&mut app, Tool::QuickSelection, [10.0, 10.0]));
        let menu = app.ui.canvas_tool_menu.clone().unwrap();
        for (label, id) in rows(&menu).iter().flatten() {
            assert!(items.iter().any(|i| i.command.id == *id) || photocraft_engine::commands::find(id).is_some(), "{label}: unknown command {id}");
        }
    }
}

#[test]
fn the_marquee_lasso_and_patch_tools_open_the_layer_menu_over_a_pixel_layer_with_nothing_selected() {
    let tools = [
        Tool::RectMarquee,
        Tool::EllipseMarquee,
        Tool::SingleRowMarquee,
        Tool::SingleColumnMarquee,
        Tool::Lasso,
        Tool::PolygonLasso,
        Tool::MagneticLasso,
        Tool::Patch,
        // The Magic Wand has its own menus (#11783, wand_menu_tests).
    ];
    for tool in tools {
        // #19566 (later) gives these tools the measured selection table (canvas_selection_menu_order_tests).
        // #10835: with nothing selected, a pixel layer gets the layer menu, the Background keeps its rows.
        for (selection, pixel, menu) in [(true, false, MEASURED_SELECTION_MENU), (false, true, COUNT_MENU), (false, false, NO_SELECTION_MENU)] {
            let mut app = if pixel { pixel_layer(&[]) } else { app() };
            if selection {
                app.run("select.rect", json!({"x": 20, "y": 20, "width": 8, "height": 8})).unwrap();
            }
            app.ui.tool = tool;
            // Outside the selection: inside it the Patch tool has a menu of its own.
            assert!(open_here(&mut app, tool, [10.0, 10.0]), "{tool:?}");
            let open_rows = rows(app.ui.canvas_tool_menu.as_ref().unwrap());
            assert_eq!(labels(open_rows), labels(menu), "{tool:?}, selection {selection}, pixel layer {pixel}");
        }
    }
}

/// The layer menu's rows act on the active layer: once another layer is active, a row still on
/// screen must not run on it, and the menu closes.
#[test]
fn the_layer_menu_does_not_act_on_a_layer_made_active_after_it_opened() {
    let mut app = pixel_layer(&[]);
    let clicked = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let other = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": clicked.0})).unwrap();
    app.ui.tool = Tool::RectMarquee;
    assert!(open_here(&mut app, Tool::RectMarquee, [10.0, 10.0]));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    assert!(super::available(&app, &menu, "layer.delete"));
    super::close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_some(), "the menu stays open over its own layer");

    app.run("layer.select", json!({"layer": other.0})).unwrap();
    assert!(!super::available(&app, &menu, "layer.delete"));
    super::close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_none());
}

/// CodeRabbit on #14668: the issue did not measure the no-selection menu over a Background, type
/// or shape layer, so those keep the menu they had (Select All, Reselect, Color Range…, Load
/// Selection…); only a pixel layer gets the layer menu.
#[test]
fn no_selection_over_a_background_type_or_shape_layer_keeps_the_old_menu() {
    for kind in ["Background", "Type", "Shape"] {
        let mut app = app();
        let background = app.session.active().and_then(|st| st.active_layer).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        match kind {
            "Background" => app.session.set_active_layer(Some(background)),
            "Type" => {
                app.run("type.create", json!({"x": 4, "y": 20, "text": "A", "size": 12})).unwrap();
            }
            _ => {
                app.run("shape.create", json!({"kind": "rect", "rect": [4, 4, 20, 20], "fill": "#ff0000"})).unwrap();
            }
        }
        let st = app.session.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert_eq!(if st.doc.is_background(layer.id) { "Background" } else { layer.content.kind_name() }, kind);
        app.ui.tool = Tool::QuickSelection;
        assert!(open_here(&mut app, Tool::QuickSelection, [10.0, 10.0]), "{kind}");
        let menu = app.ui.canvas_tool_menu.clone().unwrap();
        assert_eq!(labels(rows(&menu)), labels(NO_SELECTION_MENU), "{kind}");
    }
}
