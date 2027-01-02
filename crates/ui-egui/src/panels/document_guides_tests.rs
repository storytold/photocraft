//! #30111: the Document page's Guides section gets a Smart Guides toggle (`view.show.smartGuides`) after Lock Guides and
//! a solid/dashed guide style dropdown (`guidesGridAndSlices.guideStyle`, through `prefs.set`) after it. Guides, Lock
//! Guides, New Guide… and Clear Guides stay.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::prefs::GuideLineStyle;
use serde_json::json;

use super::properties;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(width: f32) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(width, 700.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| properties(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// The whole app with Properties floated large and no layer selected, so clicks reach the command dispatcher.
fn app_harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72, "background": "white"})).unwrap();
        app.run("select.deselectLayers", json!({})).unwrap();
        let ctx = cc.egui_ctx.clone();
        crate::menus::invoke(&mut app, &ctx, "window.panel.float", json!({"panel": "properties", "x": 300, "y": 100, "width": 340, "height": 600})).unwrap();
        app
    });
    h.run_steps(6);
    h
}

fn invoke(h: &mut H, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
}

fn pref(h: &H, key: &str) -> String {
    let prefs = h.state().session.prefs().guides_grid_and_slices.clone();
    match key {
        "guide" => prefs.guide_style.name().to_string(),
        "artboard" => prefs.artboard_guide_style.name().to_string(),
        _ => prefs.inactive_artboard_guide_style.name().to_string(),
    }
}

/// The icon button of that name: "Guides" is also the section's header, which sits above the row.
fn button<'a>(h: &'a H, name: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_role_and_label(Role::Button, name).max_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("the button")
}

fn style_dropdown(h: &H) -> egui_kittest::Node<'_> {
    h.get_by_role_and_label(Role::ComboBox, "Guide Style")
}

/// The four buttons that were there stay, in order, with the Smart Guides toggle after Lock Guides.
#[test]
fn the_row_keeps_its_buttons_and_adds_smart_guides_after_lock_guides() {
    let h = harness(300.0);
    let lefts: Vec<f32> = ["Guides", "Lock Guides", "Smart Guides"].into_iter().map(|n| button(&h, n).rect().left()).collect();
    assert!(lefts.windows(2).all(|w| w[0] < w[1]), "Guides, Lock Guides, Smart Guides left to right: {lefts:?}");
    let dropdown = style_dropdown(&h).rect();
    assert!(dropdown.left() > lefts[2], "the style dropdown follows Smart Guides");
    let (new_guide, clear) = (button(&h, "New Guide…").rect(), button(&h, "Clear Guides").rect());
    assert!(dropdown.right() <= new_guide.left(), "New Guide… follows the style dropdown: {dropdown:?} {new_guide:?}");
    assert!(new_guide.right() <= clear.left(), "Clear Guides follows New Guide…: {new_guide:?} {clear:?}");
}

/// Whether the toggle of that name reports itself pressed.
fn pressed(h: &H, name: &str) -> bool {
    button(h, name).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

/// The toggle runs `view.show.smartGuides`, from whatever state the View menu left, and shows that state pressed or not.
#[test]
fn smart_guides_toggle_runs_the_view_command() {
    let mut h = app_harness();
    assert!(h.state().ui.view.show.smart_guides, "on by default");
    assert!(pressed(&h, "Smart Guides"), "on by default, the toggle shows pressed");
    button(&h, "Smart Guides").click();
    h.run_steps(4);
    assert!(!h.state().ui.view.show.smart_guides, "a click turns smart guides off");
    assert!(!pressed(&h, "Smart Guides"), "and the toggle shows released");
    invoke(&mut h, "view.show.smartGuides");
    assert!(h.state().ui.view.show.smart_guides, "the menu turns them on");
    assert!(pressed(&h, "Smart Guides"), "the toggle follows the menu");
    button(&h, "Smart Guides").click();
    h.run_steps(4);
    assert!(!h.state().ui.view.show.smart_guides, "a click after a menu change toggles that state");
    assert!(!pressed(&h, "Smart Guides"));
}

/// The section's other view toggles show their command's check state too: each one follows its View menu command.
#[test]
fn every_view_toggle_shows_its_commands_state() {
    let mut h = app_harness();
    for (name, id) in [
        ("Rulers", "view.rulers"),
        ("Grid", "view.show.grid"),
        ("Pixel Grid", "view.show.pixelGrid"),
        ("Guides", "view.show.guides"),
        ("Lock Guides", "view.lockGuides"),
    ] {
        let before = pressed(&h, name);
        invoke(&mut h, id);
        assert_ne!(pressed(&h, name), before, "{name} follows {id}");
        invoke(&mut h, id);
        assert_eq!(pressed(&h, name), before, "{name} follows {id} back");
    }
}

/// With Extras off, Smart Guides are still on (the View menu draws a dash): the toggle shows the setting pressed, and a
/// click turns it off, as the setting says.
#[test]
fn a_toggle_shows_its_setting_while_extras_hide_it() {
    let mut h = app_harness();
    h.state_mut().ui.view.extras = false;
    h.run_steps(4);
    assert!(pressed(&h, "Smart Guides"), "the setting is on");
    button(&h, "Smart Guides").click();
    h.run_steps(4);
    assert!(!h.state().ui.view.show.smart_guides, "a click turns the setting off");
    assert!(!pressed(&h, "Smart Guides"), "and the toggle shows it off");
}

/// A key press on the focused toggle runs the command as a click does.
#[test]
fn the_smart_guides_toggle_works_by_keyboard() {
    let mut h = app_harness();
    assert!(h.state().ui.view.show.smart_guides);
    button(&h, "Smart Guides").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(4);
    assert!(!h.state().ui.view.show.smart_guides, "Space turns smart guides off");
}

/// The dropdown shows the stored style, also after Preferences changed it, and picking an entry sets only the canvas
/// guide style, through `prefs.set`.
#[test]
fn the_style_dropdown_shows_and_sets_the_canvas_guide_style() {
    let mut h = harness(300.0);
    assert_eq!(style_dropdown(&h).accesskit_node().value().as_deref(), Some("Lines"));
    let (artboard, inactive) = (pref(&h, "artboard"), pref(&h, "inactive"));
    style_dropdown(&h).click();
    h.run_steps(4);
    h.get_by_label("Dashed Lines").click();
    h.run_steps(4);
    assert_eq!(pref(&h, "guide"), "dashedLines");
    assert_eq!((pref(&h, "artboard"), pref(&h, "inactive")), (artboard, inactive), "the artboard guide styles do not change");
    assert_eq!(style_dropdown(&h).accesskit_node().value().as_deref(), Some("Dashed Lines"));
    // Changed elsewhere (Preferences, `prefs.set`): the dropdown follows.
    h.state_mut().run("prefs.set", json!({"path": "guidesGridAndSlices.guideStyle", "value": "lines"})).unwrap();
    h.run_steps(4);
    assert_eq!(style_dropdown(&h).accesskit_node().value().as_deref(), Some("Lines"));
}

/// The solid entry is one line across its box; the dashed one is several separate dashes along the same line, inside the box.
#[test]
fn the_dashed_entry_is_drawn_as_dashes_and_the_solid_one_as_a_line() {
    let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(60.0, 20.0));
    let solid = super::guide_style_segments(GuideLineStyle::Lines, rect);
    let dashed = super::guide_style_segments(GuideLineStyle::Dashed, rect);
    assert_eq!(solid.len(), 1, "one line");
    assert!(dashed.len() > 3, "several dashes: {dashed:?}");
    for [from, to] in solid.iter().chain(&dashed) {
        assert!(rect.contains(*from) && rect.contains(*to), "inside the box: {from:?} {to:?}");
        assert_eq!(from.y, rect.center().y);
    }
    assert!(dashed.iter().all(|[from, to]| to.x - from.x < solid[0][1].x - solid[0][0].x), "each dash is shorter than the line");
    assert!(dashed.windows(2).all(|w| w[0][1].x < w[1][0].x), "with gaps between them");
    assert!(super::guide_style_segments(GuideLineStyle::Dashed, egui::Rect::NOTHING).is_empty(), "nothing in an empty box");
    let thin = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(3.0, 8.0));
    assert!(super::guide_style_segments(GuideLineStyle::Lines, thin).is_empty(), "a box narrower than its insets gets no line outside it");
}

/// Exactly two entries, solid then dashed.
#[test]
fn the_dropdown_has_exactly_the_two_entries_in_order() {
    let mut h = harness(300.0);
    style_dropdown(&h).click();
    h.run_steps(4);
    // The open list's options, top to bottom (the closed face is a combo box, not an option).
    let mut entries: Vec<(f32, String)> = h
        .query_all(egui_kittest::kittest::By::new().role(Role::ListBoxOption))
        .filter_map(|n| n.accesskit_node().label().map(|l| (n.rect().top(), l)))
        .collect();
    entries.sort_by(|a, b| a.0.total_cmp(&b.0));
    let names: Vec<&str> = entries.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(names, ["Lines", "Dashed Lines"], "exactly Lines, then Dashed Lines");
}

/// Both controls explain themselves in a tooltip.
#[test]
fn both_controls_have_a_tooltip() {
    let mut h = harness(300.0);
    for (role, name, text) in [(Role::Button, "Smart Guides", "Smart Guides"), (Role::ComboBox, "Guide Style", "Style in which to draw guides")] {
        h.hover_at(egui::pos2(5.0, 695.0));
        h.run_steps(20);
        let at = h.get_by_role_and_label(role, name).rect().center();
        h.hover_at(at);
        h.run_steps(60);
        let tips: Vec<String> = h.query_all_by_role(Role::Tooltip).filter_map(|n| n.accesskit_node().label()).collect();
        assert!(tips.iter().any(|t| t == text), "{name}: {tips:?}");
    }
}

/// The row fits the panel at its default width: every control ends inside it.
#[test]
fn the_row_fits_the_panel_at_its_default_width() {
    let h = harness(300.0);
    for name in ["Guides", "Lock Guides", "Smart Guides", "New Guide…", "Clear Guides"] {
        let r = button(&h, name).rect();
        assert!(r.right() <= 300.0, "{name} ends at {} past the 300 pt panel", r.right());
    }
    assert!(style_dropdown(&h).rect().right() <= 300.0, "the style dropdown fits");
}

/// The Guides toggle stays clickable in a document with no guides, as it was: the View menu item is greyed then, the
/// panel's toggle is not, and it still runs the command.
#[test]
fn the_guides_toggle_stays_enabled_without_guides() {
    let mut h = app_harness();
    assert!(!crate::menus::is_enabled(h.state(), "view.show.guides"), "the menu item is greyed in a new document");
    assert!(!button(&h, "Guides").accesskit_node().is_disabled(), "the panel's toggle is not");
    let before = pressed(&h, "Guides");
    button(&h, "Guides").click();
    h.run_steps(4);
    assert_ne!(pressed(&h, "Guides"), before, "and a click runs the command");
}

/// Pinned, passes with and without the change: Lock Guides still runs its command.
#[test]
fn lock_guides_still_runs_its_command() {
    let mut h = app_harness();
    let lock = h.state().ui.extras.lock_guides;
    button(&h, "Lock Guides").click();
    h.run_steps(4);
    assert_ne!(h.state().ui.extras.lock_guides, lock);
}
