//! #27214: the Object Selection gear popup shows Auto Refresh and Manual Refresh as a choice of one
//! under an Object Finder Mode heading, after the Object Finder and Object Subtract check boxes and
//! before the Overlay Options.

use egui::accesskit::{Role, Toggled};
use egui::{Modifiers, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{ObjectFinderMode, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Object Selection options bar with the gear popup open.
fn gear() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.ui.tool = Tool::ObjectSelection;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 500.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    open(&mut h);
    h
}

fn open(h: &mut H) {
    let at = rect(h, "Set additional options", Role::Button);
    press(h, at);
}

fn rect(h: &H, label: &str, role: Role) -> Rect {
    h.query_all_by_label(label).find(|n| n.accesskit_node().role() == role).map(|n| n.rect()).unwrap_or_else(|| panic!("no {role:?} labelled {label}"))
}

/// Whether the row `label` with `role` reads as chosen.
fn chosen(h: &H, label: &str, role: Role) -> bool {
    h.query_all_by_label(label).find(|n| n.accesskit_node().role() == role).unwrap_or_else(|| panic!("no {role:?} labelled {label}")).accesskit_node().toggled()
        == Some(Toggled::True)
}

/// (Auto Refresh, Manual Refresh) as the popup's radio rows show them.
fn modes(h: &H) -> (bool, bool) {
    (chosen(h, "Auto Refresh", Role::MenuItemRadio), chosen(h, "Manual Refresh", Role::MenuItemRadio))
}

fn press(h: &mut H, rect: Rect) {
    let at = rect.center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

#[test]
fn the_heading_stands_between_the_check_boxes_and_the_two_refresh_modes() {
    let h = gear();
    let rows = [
        rect(&h, "Object Finder", Role::MenuItemCheckBox),
        rect(&h, "Object Subtract", Role::MenuItemCheckBox),
        rect(&h, "Object Finder Mode", Role::Heading),
        rect(&h, "Auto Refresh", Role::MenuItemRadio),
        rect(&h, "Manual Refresh", Role::MenuItemRadio),
        rect(&h, "Overlay Options", Role::Heading),
    ];
    assert!(rows.windows(2).all(|pair| pair[0].center().y < pair[1].center().y), "the rows follow each other: {rows:?}");
}

#[test]
fn picking_a_refresh_mode_moves_the_choice_and_nothing_else() {
    let mut h = gear();
    assert_eq!(modes(&h), (true, false), "Auto Refresh by default");
    let before = h.state().ui.tool_options.clone();
    for (label, mode, shown) in [("Manual Refresh", ObjectFinderMode::Manual, (false, true)), ("Auto Refresh", ObjectFinderMode::Auto, (true, false))] {
        let at = rect(&h, label, Role::MenuItemRadio);
        press(&mut h, at);
        let mut want = before.clone();
        want.object_finder_mode = mode;
        assert_eq!(h.state().ui.tool_options, want, "{label}");
        h.run_steps(20);
        open(&mut h);
        assert_eq!(modes(&h), shown, "{label}: the reopened popup");
    }
}

#[test]
fn the_check_boxes_still_toggle_on_their_own() {
    for label in ["Object Finder", "Object Subtract"] {
        let mut h = gear();
        assert!(chosen(&h, label, Role::MenuItemCheckBox), "{label} is on by default");
        let at = rect(&h, label, Role::MenuItemCheckBox);
        press(&mut h, at);
        let o = &h.state().ui.tool_options;
        assert_eq!((o.object_finder, o.object_subtract), (label != "Object Finder", label != "Object Subtract"), "{label}");
        assert_eq!(o.object_finder_mode, ObjectFinderMode::Auto, "{label} leaves the mode");
    }
}
