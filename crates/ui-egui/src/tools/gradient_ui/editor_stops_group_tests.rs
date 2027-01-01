//! #28953: the Gradient tool's Gradient Editor reads as the reference's Stops group. It opens with no stop selected,
//! and the Delete button leaves none selected. Both stop rows always show, the opacity stop's above the colour stop's:
//! the selected stop's row is live, the other greyed and empty, so nothing moves. The Eyedropper of #28959 shows only
//! while a colour stop is selected. The Layer Style dialog's Gradient Editor keeps its fields.

use craft::color_ui::gradient::{ColorStop, GradientStops, OpacityStop};
use craft::theme::Srgba;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::canvas_input::shown_tool;
use crate::dialogs::layer_style::gradient_field::{EditedGradient, GradientEditorDialog};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The opacity row's fields, then the colour row's: the role and accessible name of each.
const OPACITY_ROW: [(Role, &str); 3] = [(Role::SpinButton, "Opacity"), (Role::SpinButton, "Location of opacity stop"), (Role::Button, "Delete opacity stop")];
const COLOR_ROW: [(Role, &str); 2] = [(Role::SpinButton, "Location of color stop"), (Role::Button, "Delete color stop")];

/// The whole app over a 400 x 300 white document, the Gradient tool in Classic gradient.
fn app() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.prefs.edit(|prefs| {
            prefs.tools.enable_flick_panning = false;
            prefs.general.animated_zoom = false;
        });
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.ui.tool = Tool::Gradient;
        app.ui.tool_options.gradient_classic = true;
        app
    });
    h.run_steps(8);
    h
}

fn editor(h: &H) -> Option<&GradientEditorDialog> {
    super::open_dialog(h.state())
}

/// A pointer click at `at`: a move, a press and a release, each in a frame of its own.
fn click_at(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// Opens the tool's editor with a click on the options bar's gradient preview.
fn open(h: &mut H) {
    let at = h.get_by_label("Gradient picker").rect().center();
    click_at(h, at);
    assert!(editor(h).is_some(), "the preview opened the Gradient Editor");
}

/// Opens the tool's editor and gives it three colour stops and three opacity stops.
fn open_with_three(h: &mut H) {
    open(h);
    let ctx = h.ctx.clone();
    let id = super::dialog();
    let dialogs = &mut h.state_mut().framework.dialogs;
    dialogs.set_json_field(&ctx, id, "stops", json!([[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]])).unwrap();
    dialogs.set_json_field(&ctx, id, "opacityStops", json!([[0, 100], [0.3, 40], [1, 100]])).unwrap();
    h.run_steps(3);
}

fn dialog_node(h: &H) -> egui_kittest::Node<'_> {
    h.get_by_role_and_label(Role::Dialog, "Gradient Editor")
}

/// The field `name` with `role` in the Gradient Editor dialog (the options bar has an Opacity field too).
fn field<'h>(h: &'h H, role: Role, name: &'h str) -> egui_kittest::Node<'h> {
    dialog_node(h).get_by_role_and_label(role, name)
}

fn disabled(h: &H, role: Role, name: &str) -> bool {
    field(h, role, name).accesskit_node().is_disabled()
}

fn value(h: &H, role: Role, name: &str) -> String {
    field(h, role, name).accesskit_node().value().unwrap_or_default()
}

/// Whether the Color well shows a colour.
fn well_has_color(h: &H) -> bool {
    dialog_node(h).query_all_by_label("Color").any(|n| n.accesskit_node().value().is_some_and(|v| v.contains('#')))
}

/// The Color well: the one control labelled "Color" in the dialog (its visible label aside).
fn well(h: &H) -> egui_kittest::Node<'_> {
    let mut wells: Vec<_> = dialog_node(h).query_all_by_label("Color").filter(|n| n.accesskit_node().role() != Role::Label).collect();
    assert_eq!(wells.len(), 1, "the dialog has one Color well");
    wells.remove(0)
}

/// Whether the Color well is greyed.
fn well_disabled(h: &H) -> bool {
    let well = well(h);
    well.accesskit_node().is_disabled() || well.accesskit_node().value().is_none()
}

fn rects(h: &H) -> Vec<Rect> {
    let mut rects: Vec<Rect> = OPACITY_ROW.iter().chain(&COLOR_ROW).map(|(role, name)| field(h, *role, name).rect()).collect();
    rects.push(well(h).rect());
    rects
}

fn click_marker(h: &mut H, name: &str) {
    let at = h.get_by_role_and_label(Role::GraphicsObject, name).rect().center();
    click_at(h, at);
}

/// Every field of the opacity row greyed and empty.
fn assert_opacity_row_blank(h: &H, why: &str) {
    for (role, name) in OPACITY_ROW {
        assert!(disabled(h, role, name), "{why}: {name} is greyed");
    }
    assert_eq!(value(h, Role::SpinButton, "Opacity"), "", "{why}: Opacity is empty");
    assert_eq!(value(h, Role::SpinButton, "Location of opacity stop"), "", "{why}: the opacity Location is empty");
}

/// Every field of the colour row greyed, the Location empty and the well without a colour.
fn assert_color_row_blank(h: &H, why: &str) {
    for (role, name) in COLOR_ROW {
        assert!(disabled(h, role, name), "{why}: {name} is greyed");
    }
    assert!(!well_has_color(h) && well_disabled(h), "{why}: the well is greyed and shows no colour");
    assert_eq!(value(h, Role::SpinButton, "Location of color stop"), "", "{why}: the colour Location is empty");
}

#[test]
fn at_every_opening_no_stop_is_selected_and_both_rows_are_greyed_and_empty() {
    let mut h = app();
    open(&mut h);
    assert_eq!(editor(&h).unwrap().selected_color_stop(), None, "no colour stop is selected on opening");
    assert_opacity_row_blank(&h, "on opening");
    assert_color_row_blank(&h, "on opening");
    assert_eq!(shown_tool(h.state()), Tool::Gradient, "no Eyedropper without a selected colour stop");
    let r = rects(&h);
    assert!(r[1].center().y < r[3].center().y, "the opacity row is above the colour row: {r:?}");

    // A stop selected, then the dialog closed: the next opening again has none.
    click_marker(&mut h, "Color stop 1 of 2");
    assert_eq!(editor(&h).unwrap().selected_color_stop(), Some(0));
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    assert!(editor(&h).is_none(), "Cancel closed the editor");
    open(&mut h);
    assert_eq!(editor(&h).unwrap().selected_color_stop(), None, "no colour stop is selected on the next opening");
    assert_color_row_blank(&h, "on the next opening");
    assert_eq!(shown_tool(h.state()), Tool::Gradient, "no Eyedropper on the next opening");
}

#[test]
fn selecting_a_stop_enables_only_its_row_and_nothing_moves() {
    let mut h = app();
    open_with_three(&mut h);
    let before = rects(&h);

    click_marker(&mut h, "Color stop 2 of 3");
    assert_eq!(editor(&h).unwrap().selected_color_stop(), Some(1));
    assert!(!disabled(&h, Role::SpinButton, "Location of color stop") && !disabled(&h, Role::Button, "Delete color stop"), "the colour row is live");
    assert!(
        value(&h, Role::SpinButton, "Location of color stop").starts_with("50"),
        "the stop's location: {:?}",
        value(&h, Role::SpinButton, "Location of color stop")
    );
    assert!(well_has_color(&h), "the well shows the stop's colour");
    assert_opacity_row_blank(&h, "colour stop selected");
    assert_eq!(rects(&h), before, "selecting a colour stop moves no field");
    assert_eq!(shown_tool(h.state()), Tool::Eyedropper, "the Eyedropper shows while a colour stop is selected");

    click_marker(&mut h, "Opacity stop 2 of 3");
    assert_eq!(editor(&h).unwrap().selected_color_stop(), None, "an opacity stop is no colour stop");
    assert!(!disabled(&h, Role::SpinButton, "Opacity") && !disabled(&h, Role::SpinButton, "Location of opacity stop"), "the opacity row is live");
    assert!(value(&h, Role::SpinButton, "Opacity").starts_with("40"), "the stop's opacity: {:?}", value(&h, Role::SpinButton, "Opacity"));
    assert_color_row_blank(&h, "opacity stop selected");
    assert_eq!(rects(&h), before, "selecting an opacity stop moves no field");
    assert_eq!(shown_tool(h.state()), Tool::Gradient, "no Eyedropper with an opacity stop selected");
}

#[test]
fn the_delete_button_leaves_no_stop_selected_the_focus_in_the_editor_and_the_eyedropper_off() {
    for (marker, delete) in [("Color stop 2 of 3", "Delete color stop"), ("Opacity stop 2 of 3", "Delete opacity stop")] {
        let mut h = app();
        open_with_three(&mut h);
        click_marker(&mut h, marker);
        // From the keyboard, so the button holds the focus as it greys.
        field(&h, Role::Button, delete).focus();
        h.run_steps(2);
        assert!(field(&h, Role::Button, delete).is_focused(), "{marker}: the Delete button has the focus");
        h.key_press(Key::Space);
        h.run_steps(4);
        let stops = editor(&h).unwrap().current().stops.clone();
        assert_eq!(stops.color.len() + stops.opacity_stops().len(), 5, "{marker}: Delete removed the stop");
        assert_eq!(editor(&h).unwrap().selected_color_stop(), None, "{marker}: nothing is selected after Delete");
        assert_opacity_row_blank(&h, "after Delete");
        assert_color_row_blank(&h, "after Delete");
        assert_eq!(shown_tool(h.state()), Tool::Gradient, "{marker}: the Eyedropper is off after Delete");
        // The bar takes the focus on a marker of its own, which the focus does not select.
        let focused = dialog_node(&h)
            .query_all_by(|n| n.is_focused())
            .map(|n| (n.accesskit_node().role(), n.accesskit_node().label().unwrap_or_default()))
            .collect::<Vec<_>>();
        assert!(
            matches!(&focused[..], [(Role::GraphicsObject, name)] if name.ends_with("of 3") || name.ends_with("of 2")),
            "{marker}: a marker of the stop bar holds the focus after Delete: {focused:?}"
        );
    }
}

#[test]
fn the_delete_button_stays_greyed_with_two_stops_of_its_kind() {
    let mut h = app();
    open(&mut h);
    click_marker(&mut h, "Color stop 1 of 2");
    assert!(disabled(&h, Role::Button, "Delete color stop"), "two colour stops: Delete is greyed");
    click_marker(&mut h, "Opacity stop 2 of 2");
    assert!(disabled(&h, Role::Button, "Delete opacity stop"), "two opacity stops: Delete is greyed");
}

#[test]
fn with_no_stop_selected_tab_reaches_a_marker_and_selects_it() {
    let mut h = app();
    open(&mut h);
    let focused_marker = |h: &H| {
        dialog_node(h).query_all_by_role(Role::GraphicsObject).find(|n| n.accesskit_node().is_focused()).map(|n| n.accesskit_node().label().unwrap_or_default())
    };
    let mut reached = None;
    for _ in 0..16 {
        h.key_press(Key::Tab);
        h.run_steps(2);
        reached = focused_marker(&h);
        if reached.is_some() {
            break;
        }
    }
    let Some(name) = reached else { panic!("Tab reaches a marker of the stop bar") };
    if name.starts_with("Color stop") {
        assert!(editor(&h).unwrap().selected_color_stop().is_some(), "reaching {name} selects it");
        assert!(!disabled(&h, Role::SpinButton, "Location of color stop"), "its row is live");
    } else {
        assert!(!disabled(&h, Role::SpinButton, "Location of opacity stop"), "reaching {name} selects it: its row is live");
    }
}

#[test]
fn the_rows_location_fields_and_delete_buttons_have_names_of_their_own() {
    let mut h = app();
    open(&mut h);
    let dialog = dialog_node(&h);
    assert_eq!(dialog.query_all_by_role_and_label(Role::SpinButton, "Location").count(), 0, "no Location field without its row's name");
    assert_eq!(dialog.query_all_by_role_and_label(Role::Button, "Delete stop").count(), 0, "no Delete button without its row's name");
    for (role, name) in [
        (Role::SpinButton, "Location of opacity stop"),
        (Role::SpinButton, "Location of color stop"),
        (Role::Button, "Delete opacity stop"),
        (Role::Button, "Delete color stop"),
    ] {
        assert_eq!(dialog.query_all_by_role_and_label(role, name).count(), 1, "one {name}");
    }
}

#[test]
fn the_layer_style_gradient_editor_keeps_the_first_colour_stop_and_its_fields() {
    let mut h = app();
    let stops = GradientStops::with_opacity(
        vec![ColorStop::new(0.0, Srgba::rgb(0.0, 0.0, 0.0)), ColorStop::new(1.0, Srgba::rgb(1.0, 1.0, 1.0))],
        vec![OpacityStop::new(0.0, 1.0), OpacityStop::new(1.0, 1.0)],
    );
    h.state_mut().framework.dialogs.open(GradientEditorDialog::new(EditedGradient { stops, smoothness: 100.0 }));
    h.run_steps(4);
    let dialog = dialog_node(&h);
    assert_eq!(dialog.query_all_by_role_and_label(Role::SpinButton, "Location").count(), 1, "the selected colour stop's Location");
    assert_eq!(dialog.query_all_by_role_and_label(Role::SpinButton, "Opacity").count(), 0, "no opacity row");
    assert_eq!(dialog.query_all_by_role_and_label(Role::SpinButton, "Location of color stop").count(), 0, "no Stops group");
}
