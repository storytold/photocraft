//! #31393: each edit of a shape layer in Properties has its own History name, as in the reference application: "Change
//! Bounding Box", "Set Shape Layer Fill", "Set Shape Layer Stroke", "Change Rounded Rectangle" and a star's three. Paint
//! picks made while a popup stays open are one step. Edits made elsewhere, and those of several selected shapes, keep
//! their names.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Fill, LayerContent, LayerId, ShapeLayer};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app
}

fn add(app: &mut PhotocraftApp, mut shape: Value) -> LayerId {
    if shape["kind"] != "line" {
        shape["rect"] = json!([40, 50, 100, 80]);
    }
    shape["fill"] = json!("#d92070");
    shape["stroke"] = json!({"width": 5, "color": "#21bb66"});
    app.run("shape.create", shape).unwrap();
    app.session.active().unwrap().active_layer.unwrap()
}

/// The Properties body of the active layer. `several` as the panel passes it while several layers are selected.
fn panel(app: Box<PhotocraftApp>, several: Option<[f64; 4]>) -> H {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(420.0, 2400.0)).with_step_dt(0.25).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            let app: &mut PhotocraftApp = app;
            let layer = app.session.active().and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id).cloned()));
            if let Some(layer) = layer {
                crate::layer_props_ui::properties(app, ui, &layer, false, several);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// A panel for one new shape.
fn one(shape: Value) -> H {
    let mut app = doc();
    add(&mut app, shape);
    panel(app, None)
}

fn shape(h: &H) -> ShapeLayer {
    let st = h.state().session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Shape(shape) => shape.clone(),
        _ => panic!("a shape layer"),
    }
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn last(h: &H) -> String {
    h.state().session.active().unwrap().history.undo_label().unwrap_or_default().to_owned()
}

/// Types `text` into the field named `name` whose number is `at` among those of that name, top to bottom, and Tabs out.
fn type_into(h: &mut H, name: &str, at: usize, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .filter(|n| n.accesskit_node().label().as_deref() == Some(name))
        .nth(at)
        .unwrap_or_else(|| panic!("the {name} field {at}"))
        .click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);
}

/// Types into a field and checks that the shape changed in one step named `step`.
#[track_caller]
fn assert_typed(h: &mut H, name: &str, at: usize, text: &str, step: &str) {
    let (before, count) = (shape(h), steps(h));
    type_into(h, name, at, text);
    assert_ne!(shape(h), before, "{name} {at} = {text} changes the shape");
    assert_eq!((steps(h) - count, last(h).as_str()), (1, step), "{name} {at} = {text}");
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(3);
}

#[test]
fn a_shapes_position_and_size_fields_change_its_bounding_box() {
    for kind in [json!({"kind": "rect"}), json!({"kind": "ellipse"}), json!({"kind": "triangle"}), json!({"kind": "polygon", "sides": 6})] {
        let mut h = one(kind);
        assert_typed(&mut h, "Width", 0, "60", "Change Bounding Box");
        assert_typed(&mut h, "Height", 0, "40", "Change Bounding Box");
        assert_typed(&mut h, "X position", 0, "90", "Change Bounding Box");
        assert_typed(&mut h, "Y position", 0, "20", "Change Bounding Box");
        // The Shape section's own pair.
        assert_typed(&mut h, "Width", 1, "71", "Change Bounding Box");
        assert_typed(&mut h, "Height", 1, "52", "Change Bounding Box");
    }
}

#[test]
fn a_plain_path_has_the_same_names() {
    let path = json!({"subpaths": [{"closed": true, "knots": [{"anchor": [20, 20]}, {"anchor": [120, 30]}, {"anchor": [60, 110]}]}]});
    let mut app = doc();
    app.run("shape.create", json!({"kind": "path", "path": path, "fill": "#d92070"})).unwrap();
    let mut h = panel(app, None);
    assert_typed(&mut h, "Width", 0, "60", "Change Bounding Box");
    assert_typed(&mut h, "X position", 0, "90", "Change Bounding Box");
    assert_typed(&mut h, "Stroke width", 0, "7", "Set Shape Layer Stroke");
}

#[test]
fn a_live_line_keeps_scale_paths_for_its_size() {
    let mut h = one(json!({"kind": "line", "from": [50, 60], "to": [250, 160], "weight": 6}));
    assert_typed(&mut h, "Width", 0, "150", "Scale Paths");
    assert_typed(&mut h, "Height", 0, "12", "Scale Paths");
    assert_typed(&mut h, "X position", 0, "90", "Change Bounding Box");
}

#[test]
fn corners_and_stars_have_their_names() {
    let mut h = one(json!({"kind": "rect"}));
    assert_typed(&mut h, "Corner radius", 0, "12", "Change Rounded Rectangle");
    assert_typed(&mut h, "Top Left", 0, "4", "Change Rounded Rectangle");

    let mut h = one(json!({"kind": "polygon", "sides": 5, "starRatio": 0.5}));
    assert_typed(&mut h, "Star ratio", 0, "70", "Change Polygon Sides Indent");
    assert_typed(&mut h, "Sides", 0, "8", "Change Polygon Sides");
    assert_typed(&mut h, "Corner radius", 0, "3", "Change Rounded Polygon");
}

#[test]
fn a_regular_polygon_and_a_triangle_keep_the_names_they_had() {
    let mut h = one(json!({"kind": "polygon", "sides": 5}));
    assert_typed(&mut h, "Sides", 0, "8", "Change Polygon Sides");
    assert_typed(&mut h, "Corner radius", 0, "3", "Change Rounded Polygon");
    assert_typed(&mut h, "Star ratio", 0, "60", "Change Polygon Sides Indent");
    let mut h = one(json!({"kind": "triangle"}));
    assert_typed(&mut h, "Corner radius", 0, "3", "Change Rounded Triangle");
}

#[test]
fn the_strokes_width_and_style_set_the_stroke() {
    let mut h = one(json!({"kind": "rect"}));
    assert_typed(&mut h, "Stroke width", 0, "9", "Set Shape Layer Stroke");
    click(&mut h, Role::Button, "Stroke style");
    let count = steps(&h);
    click(&mut h, Role::ComboBox, "Alignment");
    h.get_by_label("Outside").click();
    h.run_steps(3);
    assert_eq!(shape(&h).stroke.unwrap().align, photocraft_doc::vector::StrokeAlign::Outside, "the alignment lands");
    assert_eq!((steps(&h) - count, last(&h).as_str()), (1, "Set Shape Layer Stroke"));
}

#[test]
fn picks_in_one_open_popup_are_one_step() {
    for (chip, step) in [("Fill", "Set Shape Layer Fill"), ("Stroke", "Set Shape Layer Stroke")] {
        let paint = |h: &H| {
            let sh = shape(h);
            if chip == "Fill" { sh.fill } else { sh.stroke.map(|s| s.paint) }
        };
        let mut h = one(json!({"kind": "rect"}));
        let (original, count) = (paint(&h), steps(&h));
        click(&mut h, Role::ColorWell, chip);
        click(&mut h, Role::RadioButton, "Gradient");
        assert!(matches!(paint(&h), Some(Fill::Gradient { .. })), "{chip}: the gradient lands");
        assert_eq!((steps(&h) - count, last(&h).as_str()), (1, step), "{chip}: the first pick");
        click(&mut h, Role::RadioButton, "Solid");
        assert!(matches!(paint(&h), Some(Fill::Solid(_))), "{chip}: the solid colour lands");
        click(&mut h, Role::RadioButton, "Gradient");
        assert_eq!((steps(&h) - count, last(&h).as_str()), (1, step), "{chip}: later picks join the first");

        // Closed and opened again: a step of its own.
        h.key_press(Key::Escape);
        h.run_steps(3);
        click(&mut h, Role::ColorWell, chip);
        click(&mut h, Role::RadioButton, "Solid");
        assert_eq!((steps(&h) - count, last(&h).as_str()), (2, step), "{chip}: a new opening");
        // No Color closes the popup and still belongs to it.
        click(&mut h, Role::RadioButton, "No Color");
        assert_eq!(steps(&h) - count, 2, "{chip}: No Color in the same popup");

        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(3);
        assert_eq!(paint(&h), original, "{chip}: two undos bring the first paint back");
    }
}

/// The chips open each other's popup without closing one first: going to the other and back is a new opening too.
#[test]
fn a_look_into_the_other_popup_ends_the_run() {
    // The open popup can cover the other chip, so the chips are pressed as with the keyboard or a screen reader.
    let open = |h: &mut H, chip: &str| {
        h.get_by_role_and_label(Role::ColorWell, chip).click_accesskit();
        h.run_steps(3);
        let popups: Vec<egui::Id> = craft::ui::runtime::overlay::open_popups(&h.ctx).iter().map(|popup| popup.0).collect();
        assert_eq!(popups.len(), 1, "{chip}: its popup alone is open");
        popups
    };
    for (chip, other) in [("Fill", "Stroke"), ("Stroke", "Fill")] {
        let mut h = one(json!({"kind": "rect"}));
        let count = steps(&h);
        let first = open(&mut h, chip);
        click(&mut h, Role::RadioButton, "Gradient");
        assert_ne!(open(&mut h, other), first, "{other}: its popup takes the place of the first");
        assert_eq!(open(&mut h, chip), first, "{chip}: open again");
        click(&mut h, Role::RadioButton, "Solid");
        assert_eq!(steps(&h) - count, 2, "{chip}: a step for each opening");
        click(&mut h, Role::RadioButton, "Gradient");
        assert_eq!(steps(&h) - count, 2, "{chip}: picks of the second opening join");
    }
}

#[test]
fn fill_and_stroke_picks_stay_apart_and_an_undo_ends_the_run() {
    let mut h = one(json!({"kind": "rect"}));
    let count = steps(&h);
    click(&mut h, Role::ColorWell, "Fill");
    click(&mut h, Role::RadioButton, "Gradient");
    h.key_press(Key::Escape);
    h.run_steps(3);
    click(&mut h, Role::ColorWell, "Stroke");
    click(&mut h, Role::RadioButton, "Gradient");
    assert_eq!((steps(&h) - count, last(&h).as_str()), (2, "Set Shape Layer Stroke"));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!((steps(&h) - count, last(&h).as_str()), (1, "Set Shape Layer Fill"));
    click(&mut h, Role::RadioButton, "Gradient");
    assert_eq!((steps(&h) - count, last(&h).as_str()), (2, "Set Shape Layer Stroke"), "a pick after the undo is a new step");
}

#[test]
fn several_selected_shapes_keep_todays_names() {
    let mut app = doc();
    let a = add(&mut app, json!({"kind": "rect"}));
    let b = add(&mut app, json!({"kind": "rect"}));
    app.run("layer.select", json!({"layers": [a.0, b.0]})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2, "setup selects both");
    let mut h = panel(app, Some([40.0, 50.0, 140.0, 130.0]));
    type_into(&mut h, "X position", 0, "90");
    assert_eq!(last(&h), "Move");
    type_into(&mut h, "Width", 0, "60");
    assert_eq!(last(&h), "Free Transform");
    assert_typed(&mut h, "Stroke width", 0, "9", "Edit Shape");
    assert_typed(&mut h, "Top Left", 0, "9", "Edit Shape");
}

#[test]
fn edits_made_elsewhere_keep_their_names() {
    let mut app = doc();
    let id = add(&mut app, json!({"kind": "rect"})).0;
    let mut check = |command: &str, params: Value, step: &str| {
        app.run(command, params.clone()).unwrap();
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some(step), "{command} {params}");
    };
    check("shape.edit", json!({"layer": id, "fill": "#336699"}), "Edit Shape");
    check("shape.edit", json!({"layer": id, "stroke": {"width": 9}}), "Edit Shape");
    check("shape.edit", json!({"layer": id, "radii": [5, 5, 5, 5]}), "Edit Shape");
    check("shape.edit", json!({"layer": id, "rect": [10, 10, 60, 60]}), "Edit Shape");
    check("edit.transform", json!({"layer": id, "scaleX": 50}), "Free Transform");
    check("layer.translate", json!({"layer": id, "dx": 5, "dy": 0}), "Move");
}

#[test]
fn a_step_name_needs_the_parameter_it_is_named_after() {
    let mut app = doc();
    let id = add(&mut app, json!({"kind": "rect"})).0;
    let steps = app.session.active().unwrap().history.past_len();
    for params in [
        json!({"layer": id, "fill": "#336699", "stepName": "Set Shape Layer Stroke"}),
        json!({"layer": id, "stroke": {"width": 9}, "stepName": "Change Bounding Box"}),
        json!({"layer": id, "fill": "#336699", "stepName": "Anything"}),
        // Values that change nothing, next to a fill that would: no value, a wrong type, another kind of shape.
        json!({"layer": id, "fill": "#336699", "radii": null, "stepName": "Change Rounded Rectangle"}),
        json!({"layer": id, "fill": "#336699", "radii": [5, 5], "stepName": "Change Rounded Rectangle"}),
        json!({"layer": id, "fill": "#336699", "rect": null, "stepName": "Change Bounding Box"}),
        json!({"layer": id, "fill": "#336699", "starRatio": 0.5, "stepName": "Change Polygon Sides Indent"}),
        json!({"layer": id, "fill": "#336699", "sides": 6, "stepName": "Change Polygon Sides"}),
        json!({"layer": id, "fill": "#336699", "cornerRadius": 4, "stepName": "Change Rounded Polygon"}),
        json!({"layer": id, "kind": "star", "fill": "#336699", "sides": "6", "stepName": "Change Polygon Sides"}),
        json!({"layer": id, "kind": "triangle", "cornerRadius": 4, "stepName": "Change Rounded Polygon"}),
    ] {
        assert!(app.run("shape.edit", params.clone()).is_err(), "{params}");
    }
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "a refused edit adds no step");
    for (params, step) in [
        (json!({"layer": id, "radii": 5, "stepName": "Change Rounded Rectangle"}), "Change Rounded Rectangle"),
        (json!({"layer": id, "fill": null, "stepName": "Set Shape Layer Fill"}), "Set Shape Layer Fill"),
        (json!({"layer": id, "kind": "star", "sides": 6, "stepName": "Change Polygon Sides"}), "Change Polygon Sides"),
        (json!({"layer": id, "kind": "polygon", "cornerRadius": 4, "stepName": "Change Rounded Polygon"}), "Change Rounded Polygon"),
    ] {
        app.run("shape.edit", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some(step), "{params}");
    }
}

/// "Change Bounding Box" is a shape layer's step: the layers named or selected must all be shapes. A layer linked to
/// the shape moves along as it does without a name.
#[test]
fn a_bounding_box_step_needs_shape_layers() {
    let mut app = doc();
    let shape = add(&mut app, json!({"kind": "rect"})).0;
    app.run("layer.new.layer", json!({})).unwrap();
    let pixels = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    let count = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
    let calls = [("layer.translate", json!({"dx": 5, "dy": 0})), ("edit.transform", json!({"scaleX": 50}))];
    let named = |params: &Value, extra: Value| {
        let mut params = params.clone();
        params["stepName"] = json!("Change Bounding Box");
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        params
    };
    let before = count(&app);
    for (command, params) in &calls {
        for extra in [json!({"layer": pixels}), json!({})] {
            let params = named(params, extra);
            assert!(app.run(command, params.clone()).is_err(), "{command} {params}");
        }
    }
    let both = named(&calls[1].1, json!({"layers": [shape, pixels]}));
    assert!(app.run("edit.transform", both).is_err(), "one of two layers is no shape");
    assert_eq!(count(&app), before, "a refused call adds no step");

    app.run("layer.select", json!({"layer": shape, "mode": "add"})).unwrap();
    app.run("layer.linkLayers", json!({})).unwrap();
    app.run("layer.select", json!({"layer": shape})).unwrap();
    for (command, params) in &calls {
        for extra in [json!({"layer": shape}), json!({})] {
            let (params, before) = (named(params, extra), count(&app));
            app.run(command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
            assert_eq!((count(&app) - before, app.session.active().unwrap().history.undo_label()), (1, Some("Change Bounding Box")), "{command} {params}");
        }
    }
}

/// Drags the popup's hue slider from `from` to `to` of its length, a pass for each of four moves. The Color panel above
/// the popup has one too.
fn drag_hue(h: &mut H, from: f32, to: f32) {
    let bars = h.query_all_by_role_and_label(Role::Slider, "Hue").map(|bar| bar.rect());
    let bar = bars.max_by(|a, b| a.min.y.total_cmp(&b.min.y)).expect("the popup has a hue slider");
    let at = |t: f32| if bar.width() > bar.height() { bar.lerp_inside(vec2(t, 0.5)) } else { bar.lerp_inside(vec2(0.5, t)) };
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(at(from)));
    h.event(button(at(from), true));
    h.run_steps(1);
    for step in 1..=4 {
        h.event(egui::Event::PointerMoved(at(from + (to - from) * step as f32 / 4.0)));
        h.run_steps(1);
    }
    h.event(button(at(to), false));
    h.run_steps(3);
}

#[test]
fn drags_in_the_popups_picker_are_one_step_too() {
    let mut h = one(json!({"kind": "rect"}));
    let (original, count) = (shape(&h).fill, steps(&h));
    click(&mut h, Role::ColorWell, "Fill");
    drag_hue(&mut h, 0.2, 0.4);
    let first = shape(&h).fill;
    assert_ne!(first, original, "the drag changes the fill");
    assert_eq!((steps(&h) - count, last(&h).as_str()), (1, "Set Shape Layer Fill"), "a whole drag is one step");
    drag_hue(&mut h, 0.5, 0.8);
    assert_ne!(shape(&h).fill, first, "the second drag changes it again");
    assert_eq!(steps(&h) - count, 1, "and joins the first");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(shape(&h).fill, original);
}
