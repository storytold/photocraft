//! A right-click on W, H, X or Y in Properties › Transform opens that field's units menu, and no menu while a transform
//! box is open (#25388). It used to open the text-field menu in both cases.
//!
//! Each test drives the whole window with pointer and key events.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

const FIELDS: [&str; 4] = ["Width", "Height", "X position", "Y position"];
const UNITS: [&str; 6] = ["Pixels", "Inches", "Centimeters", "Millimeters", "Points", "Picas"];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// A pixel layer filled 300 × 150 at (150, 75).
    Pixels,
    /// A live rectangle of the same box.
    Shape,
}

/// A 900 × 600 document at 150 ppi with one layer of `kind`, under the Move tool.
fn harness(kind: Kind) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 900, "height": 600, "resolution": 150})).unwrap();
        app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
        match kind {
            Kind::Pixels => {
                app.run("layer.new.layer", json!({"name": "Color"})).unwrap();
                app.run("select.rect", json!({"x": 150, "y": 75, "width": 300, "height": 150})).unwrap();
                app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
                app.run("select.deselect", json!({})).unwrap();
            }
            Kind::Shape => {
                app.run("shape.create", json!({"kind": "rect", "rect": [150, 75, 300, 150], "fill": "#cc6644"})).unwrap();
            }
        }
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(5);
    h
}

/// Where the panel's `label` field stands: below the options bar, which has fields of the same names during a transform.
fn field_at(h: &H, label: &str) -> Pos2 {
    let node = h.query_all_by_role_and_label(Role::SpinButton, label).find(|node| node.rect().min.y > 100.0);
    node.unwrap_or_else(|| panic!("the panel's {label} field")).rect().center()
}

/// What the panel's W, H, X and Y read.
fn values(h: &H) -> [f64; 4] {
    FIELDS.map(|label| {
        let node = h.query_all_by_role_and_label(Role::SpinButton, label).find(|node| node.rect().min.y > 100.0);
        node.and_then(|node| node.accesskit_node().numeric_value()).unwrap_or_else(|| panic!("the panel's {label} value"))
    })
}

fn close(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
}

fn click(h: &mut H, at: Pos2, button: PointerButton) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.run_steps(2);
}

/// The open menu's rows, top to bottom, whatever their kind, and whether each is checked.
fn rows(h: &H) -> Vec<(String, bool)> {
    let mut rows: Vec<_> = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        // The menu bar's own entries stand at the top of the window.
        .filter(|node| node.rect().min.y > 60.0)
        .map(|node| (node.rect().min.y, node.accesskit_node().label().unwrap_or_default(), node.accesskit_node().toggled() == Some(Toggled::True)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name, checked)| (name, checked)).collect()
}

fn pick(h: &mut H, field: &str, unit: &str) {
    let at = field_at(h, field);
    click(h, at, PointerButton::Secondary);
    let row = h.query_all_by_label(unit).find(|node| node.rect().min.y > 60.0).unwrap_or_else(|| panic!("{field}'s menu lists {unit}")).rect().center();
    click(h, row, PointerButton::Primary);
}

fn type_into(h: &mut H, field: &str, text: &str) {
    let at = field_at(h, field);
    click(h, at, PointerButton::Primary);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn bounds(h: &H) -> [i32; 4] {
    let st = h.state().session.active().unwrap();
    let r = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    [r.x0, r.y0, r.x1, r.y1]
}

/// Each field opens the six units with its own one checked, and a pick changes how that field reads: not the layer, not
/// History, not the other fields and not the rulers.
#[test]
fn each_field_shows_in_the_unit_picked_from_its_menu() {
    let mut h = harness(Kind::Pixels);
    let (steps_before, bounds_before) = (steps(&h), bounds(&h));
    let mut expected = [300.0, 150.0, 150.0, 75.0];
    assert!(close(values(&h), expected), "pixels at first: {:?}", values(&h));
    for (at, field) in FIELDS.into_iter().enumerate() {
        let spot = field_at(&h, field);
        click(&mut h, spot, PointerButton::Secondary);
        assert_eq!(rows(&h), UNITS.map(|unit| (unit.to_owned(), unit == "Pixels")), "{field}'s menu");
        h.key_press(Key::Escape);
        h.run_steps(4);
        assert!(rows(&h).is_empty(), "Escape closes the menu");
        pick(&mut h, field, "Inches");
        expected[at] /= 150.0;
        assert!(close(values(&h), expected), "only {field} turns to inches: {:?}, not {expected:?}", values(&h));
    }
    assert_eq!((steps(&h), bounds(&h)), (steps_before, bounds_before), "a pick edits nothing");
    assert_eq!(h.state().session.prefs().units_and_rulers.rulers, photocraft_engine::prefs::Unit::Pixels, "the rulers keep their unit");
}

/// A number typed into a field is in the field's own unit, and one with a unit converts at the document's resolution.
#[test]
fn typed_values_read_in_the_fields_unit() {
    let mut h = harness(Kind::Pixels);
    pick(&mut h, "X position", "Inches");
    type_into(&mut h, "X position", "2");
    assert_eq!(bounds(&h)[0], 300, "2 in at 150 ppi");
    type_into(&mut h, "Y position", "150");
    assert_eq!(bounds(&h)[1], 150, "Y still reads pixels");
    type_into(&mut h, "Y position", "2 in");
    assert_eq!(bounds(&h)[1], 300, "a typed unit converts at the document's resolution");
}

/// A shape takes the smallest step the inch field shows, though it is far under half a pixel: also from a width that
/// stands barely more than half a step below the typed one.
#[test]
fn a_shape_takes_a_thousandth_of_an_inch() {
    for (width, typed, inches) in [(300.0, "2.001", 2.001), (300.2239, "2.002", 2.002)] {
        let mut h = harness(Kind::Shape);
        h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [150, 75, width, 150], "fill": "#cc6644"})).unwrap();
        h.run_steps(4);
        pick(&mut h, "Width", "Inches");
        type_into(&mut h, "Width", typed);
        let st = h.state().session.active().unwrap();
        let photocraft_doc::LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("still a shape") };
        let bounds = shape.path.control_bounds().unwrap();
        assert!((bounds.2 - bounds.0 - inches * 150.0).abs() < 0.01, "{typed} in from {width} px at 150 ppi: {bounds:?}");
    }
}

/// The picks hold until the rulers' unit changes, which every field follows again; the old ruler unit does not bring them
/// back.
#[test]
fn a_new_ruler_unit_takes_the_fields_back() {
    let mut h = harness(Kind::Pixels);
    pick(&mut h, "Width", "Inches");
    h.state_mut().run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "points"})).unwrap();
    h.run_steps(4);
    assert!(close(values(&h), [144.0, 72.0, 72.0, 36.0]), "all in points: {:?}", values(&h));
    h.state_mut().run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    h.run_steps(4);
    assert!(close(values(&h), [300.0, 150.0, 150.0, 75.0]), "all in pixels again: {:?}", values(&h));
}

/// While a transform box is open a right-click opens no menu, on read-only fields and on a live shape's greyed ones, and
/// leaves the box open; once it closes the units menu is back.
#[test]
fn no_menu_opens_while_a_transform_box_is_open() {
    for kind in [Kind::Pixels, Kind::Shape] {
        let mut h = harness(kind);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
        h.run_steps(4);
        for field in FIELDS {
            let at = field_at(&h, field);
            click(&mut h, at, PointerButton::Secondary);
            assert!(rows(&h).is_empty(), "{field} opens no menu: {:?}", rows(&h));
        }
        assert!(h.state().ui.transform.is_some(), "the box stays open");
        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(4);
        let at = field_at(&h, "Width");
        click(&mut h, at, PointerButton::Secondary);
        assert_eq!(rows(&h).len(), UNITS.len(), "the units menu is back");
    }
}

/// The section over selected path components has the same menus, and shares the picked units with the layer's.
#[test]
fn a_selected_path_component_has_the_units_menu_too() {
    let mut h = harness(Kind::Pixels);
    let app = h.state_mut();
    let square = json!({"closed": true, "knots": [[150, 300], [450, 300], [450, 450], [150, 450]]});
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [square]}})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::PathSelection;
    crate::canvas::tool_event(app, crate::canvas::ToolEvent::Down { x: 150.0, y: 400.0, pressure: 1.0 }, Modifiers::NONE);
    crate::canvas::tool_event(app, crate::canvas::ToolEvent::Up { x: 150.0, y: 400.0 }, Modifiers::NONE);
    h.run_steps(4);
    assert!(close(values(&h), [300.0, 150.0, 150.0, 300.0]), "the component's box: {:?}", values(&h));
    pick(&mut h, "Y position", "Inches");
    assert!(close(values(&h), [300.0, 150.0, 150.0, 2.0]), "Y in inches: {:?}", values(&h));
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);
    assert!(close(values(&h), [300.0, 150.0, 150.0, 0.5]), "the layer's Y in inches too: {:?}", values(&h));
}
