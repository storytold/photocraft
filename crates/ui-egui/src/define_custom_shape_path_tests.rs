//! #14284: Define Custom Shape from the Edit menu or Pen right-click menu stores the targeted
//! path (saved path, Work Path, active shape layer or vector mask) instead of failing with
//! "no such path" or ignoring the targeted path.

use craft::keymap::Mods;
use egui::{pos2, vec2};
use egui_kittest::Harness;
use photocraft_doc::vector::{Knot, Path, PathOp, Subpath, VectorMask};
use photocraft_doc::{Color, Fill, Layer, LayerContent, LayerId, NamedPath, ShapeLayer};
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{set, top};
use crate::state::Tool;

const COMMAND: &str = "edit.defineCustomShape";
type H = Harness<'static, Box<PhotocraftApp>>;

fn polygon(points: &[[f64; 2]], op: PathOp) -> Subpath {
    Subpath { knots: points.iter().map(|[x, y]| Knot::corner(*x, *y)).collect(), closed: true, op }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Path {
    Path::new(vec![polygon(&[[x, y], [x + w, y], [x + w, y + h], [x, y + h]], PathOp::Combine)])
}

fn harness(setup: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let mut setup = Some(setup);
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        if let Some(f) = setup.take() {
            f(&mut app);
        }
        app
    });
    h.run_steps(3);
    h
}

fn add_shape_layer(app: &mut PhotocraftApp, name: &str, path: Path) -> LayerId {
    let mut id = LayerId(0);
    app.session
        .edit("add shape layer", |doc, active| {
            let layer = Layer::new(name, LayerContent::Shape(ShapeLayer { path, fill: Some(Fill::Solid(Color::rgb(0.2, 0.5, 0.9))), ..Default::default() }));
            id = doc.insert_above(None, layer);
            *active = Some(id);
            Ok(())
        })
        .unwrap();
    id
}

fn confirm_edit_menu(h: &mut H, name: &str) -> Result<Path, String> {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({}))?;
    let id = top(h.state());
    h.run_steps(4);
    set(h.state_mut(), id, "name", json!(name))?;
    crate::dialogs::confirm(h.state_mut(), &ctx, id)?;
    let stored = h.state().session.edit_state.custom_shapes.iter().find(|s| s.name == name).ok_or_else(|| format!("missing shape {name}"))?;
    Ok(stored.path.clone())
}

fn confirm_pen_menu(h: &mut H, name: &str) -> Result<Path, String> {
    let ctx = h.ctx.clone();
    assert!(crate::canvas::canvas_tool_menu::open_at(h.state_mut(), Tool::Pen, Mods::NONE, pos2(30.0, 30.0), [20.0, 20.0], None));
    crate::canvas::canvas_tool_menu::choose(h.state_mut(), &ctx, COMMAND);
    let id = top(h.state());
    h.run_steps(4);
    set(h.state_mut(), id, "name", json!(name))?;
    crate::dialogs::confirm(h.state_mut(), &ctx, id)?;
    let stored = h.state().session.edit_state.custom_shapes.iter().find(|s| s.name == name).ok_or_else(|| format!("missing shape {name}"))?;
    Ok(stored.path.clone())
}

#[test]
fn edit_menu_stores_active_shape_layer_without_work_path() {
    let shape = rect(40.0, 30.0, 120.0, 80.0);
    let shape_for_setup = shape.clone();
    let mut h = harness(move |app| {
        add_shape_layer(app, "Box", shape_for_setup);
        app.ui.selected_path = Some("layer".into());
    });
    let stored = confirm_edit_menu(&mut h, "Shape Box").unwrap();
    assert_eq!(stored, shape);
}

#[test]
fn edit_menu_stores_targeted_saved_path_and_combines_with_shape_layer() {
    let work = rect(10.0, 10.0, 30.0, 30.0);
    let first = rect(20.0, 80.0, 160.0, 25.0);
    let second = rect(250.0, 20.0, 25.0, 160.0);
    let layer_shape = rect(100.0, 140.0, 90.0, 70.0);
    let (w, f, s, l) = (work.clone(), first.clone(), second.clone(), layer_shape.clone());
    let mut h = harness(move |app| {
        app.session
            .edit("paths", |doc, _| {
                doc.work_path = Some(w);
                doc.paths.push(NamedPath { name: "First".into(), path: f, psd_raw: None, symmetry: None });
                doc.paths.push(NamedPath { name: "Second".into(), path: s, psd_raw: None, symmetry: None });
                Ok(())
            })
            .unwrap();
        app.ui.selected_path = Some("First".into());
    });

    // With a saved path targeted on a pixel layer, OK stores that saved path (not Work Path or the last saved path).
    let stored = confirm_edit_menu(&mut h, "Saved First").unwrap();
    assert_eq!(stored, first);

    // With the Work Path targeted, OK still stores the Work Path.
    h.state_mut().ui.selected_path = Some("work".into());
    let stored_work = confirm_edit_menu(&mut h, "From Work").unwrap();
    assert_eq!(stored_work, work);

    // With a shape layer active AND a saved path targeted, both are stored together in one shape.
    add_shape_layer(h.state_mut(), "Card", l);
    h.state_mut().ui.selected_path = Some("First".into());
    let combined = confirm_edit_menu(&mut h, "Card + First").unwrap();
    assert_eq!(combined.subpaths.len(), 2, "both the shape layer and targeted saved path are stored");
    assert_eq!(combined.control_bounds(), Some((20.0, 80.0, 190.0, 210.0)));
}

#[test]
fn pen_right_click_stores_shape_layer_and_vector_mask_via_layer_spec() {
    let mut holed = rect(40.0, 40.0, 140.0, 100.0);
    holed.subpaths.push(polygon(&[[70.0, 60.0], [150.0, 60.0], [150.0, 120.0], [70.0, 120.0]], PathOp::Subtract));
    let holed_setup = holed.clone();
    let mut h = harness(move |app| {
        add_shape_layer(app, "Frame", holed_setup);
        app.ui.selected_path = Some("layer".into());
        app.ui.tool = Tool::Pen;
    });
    let stored = confirm_pen_menu(&mut h, "Pen Frame").unwrap();
    // The cut-out is stored as a plain outline (its winding and operation change), so compare where the outlines are.
    let outlines = |p: &Path| p.subpaths.iter().map(|s| Path::new(vec![s.clone()]).control_bounds()).collect::<Vec<_>>();
    assert_eq!(outlines(&stored), outlines(&holed), "Pen right-click on a shape layer stores the layer path without doubling or failing");

    // Active pixel layer with a vector mask: Pen right-click also sends "path": "layer" and succeeds.
    let mask_path = rect(50.0, 50.0, 110.0, 90.0);
    let mask_setup = mask_path.clone();
    let mut h = harness(move |app| {
        app.session
            .edit("vector mask", |doc, active| {
                let mut layer = Layer::new("Masked", LayerContent::Raster(photocraft_raster::Surface::new(doc.pixel_format())));
                layer.vector_mask = Some(VectorMask::new(mask_setup));
                let id = doc.insert_above(None, layer);
                *active = Some(id);
                Ok(())
            })
            .unwrap();
        app.ui.selected_path = Some("layer".into());
        app.ui.tool = Tool::Pen;
    });
    let stored_mask = confirm_pen_menu(&mut h, "Pen Mask").unwrap();
    assert_eq!(stored_mask, mask_path);
}

#[test]
fn pen_right_click_commits_pending_shape_mode_path_and_stores_it() {
    let mut h = harness(|app| {
        app.ui.tool = Tool::Pen;
        app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Shape;
        for pt in [[40.0, 40.0], [160.0, 40.0], [100.0, 140.0]] {
            crate::canvas::testing::click(app, pt, egui::Modifiers::NONE);
        }
        assert!(app.ui.pen.is_some(), "a pending Shape-mode Pen path is in progress");
    });
    let stored = confirm_pen_menu(&mut h, "Pending Triangle").unwrap();
    assert_eq!(stored.subpaths.len(), 1);
    assert_eq!(stored.control_bounds(), Some((40.0, 40.0, 160.0, 140.0)));
}

#[test]
fn nonexistent_or_missing_layer_path_returns_error_without_storing() {
    let mut h = harness(|app| {
        app.session
            .edit("work path", |doc, _| {
                doc.work_path = Some(rect(10.0, 10.0, 50.0, 50.0));
                Ok(())
            })
            .unwrap();
    });
    let before = h.state().session.edit_state.custom_shapes.len();
    for bad_path in ["Missing Path", "layer", ""] {
        let res = h.state_mut().run(COMMAND, json!({"path": bad_path, "name": "Nope"}));
        assert!(res.is_err(), "path={bad_path:?} must fail on a pixel layer with no matching path");
    }
    assert_eq!(h.state().session.edit_state.custom_shapes.len(), before);
}
