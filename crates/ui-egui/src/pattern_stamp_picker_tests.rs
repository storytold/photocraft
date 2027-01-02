//! #12872: the Pattern Stamp's options bar shows the current pattern as a swatch with the pattern picker, after the
//! brush Angle and before Aligned, and the swatch, Aligned and Impressionist carry the reference's tooltips. A pick
//! changes the swatch and the next stroke's pattern; our own Scale and Pattern Angle fields stay after them.

use egui::accesskit::Role;
use egui::{Modifiers, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The swatch's (and its popup's) accessible name.
const SWATCH: &str = "Patterns";

fn bar_with(app: Box<PhotocraftApp>) -> H {
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(2400.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    app.ui.tool = Tool::PatternStamp;
    app
}

/// The control named `label`, not its caption's text node.
fn control(h: &H, label: &str) -> Rect {
    let named = move |n: &egui_kittest::kittest::AccessKitNode<'_>| n.role() != Role::Label && n.label().is_some_and(|l| l.trim_end_matches(':') == label);
    h.query_all(egui_kittest::kittest::by().predicate(named)).next().unwrap_or_else(|| panic!("no {label:?} on the bar")).rect()
}

/// The description (tooltip) of the control named `label`.
fn tip(h: &H, label: &str) -> Option<String> {
    let named = move |n: &egui_kittest::kittest::AccessKitNode<'_>| n.role() != Role::Label && n.label().is_some_and(|l| l.trim_end_matches(':') == label);
    let node = h.query_all(egui_kittest::kittest::by().predicate(named)).next()?;
    node.accesskit_node().description().map(|d| d.to_string())
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The picker's popup, while it is open.
fn popup(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some(SWATCH)).map(|n| n.rect())
}

/// Opens the picker and clicks the tile of the pattern `name` in it.
fn pick(h: &mut H, name: &str) {
    let swatch = control(h, SWATCH);
    click(h, swatch.center());
    let popover = popup(h).expect("a click on the swatch opens the pattern picker");
    let tile = h.query_all_by_label_contains(name).map(|n| n.rect()).find(|r| popover.contains(r.center())).unwrap_or_else(|| panic!("no {name:?} tile"));
    click(h, tile.center());
}

/// The pattern the Pattern Stamp paints with: its own pick, else the shared selection (#12868).
fn current(h: &H) -> Option<String> {
    let app = h.state();
    let id = crate::retouch_ui::pattern_stamp_pattern_id(app)?;
    app.session.patterns.items.iter().find(|p| p.id == id).map(|p| p.display_name().to_owned())
}

#[test]
fn the_swatch_sits_after_angle_and_before_aligned_and_impressionist() {
    let h = bar_with(app());
    let xs = [
        control(&h, "Angle").center().x,
        control(&h, SWATCH).center().x,
        control(&h, "Aligned").center().x,
        control(&h, "Impressionist").center().x,
        control(&h, "Pattern Angle").center().x,
    ];
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right: {xs:?}");
    assert!(!h.query_all_by_role(Role::ComboBox).any(|n| n.accesskit_node().label().as_deref() == Some("Pattern")), "the name dropdown is gone");
}

#[test]
fn the_swatch_aligned_and_impressionist_have_the_reference_tooltips() {
    let h = bar_with(app());
    assert_eq!(tip(&h, "Aligned").as_deref(), Some("Use same offset for each stroke"));
    assert_eq!(tip(&h, "Impressionist").as_deref(), Some("Render the pattern as paint dabs for an impressionist effect"));
    let held = photocraft_engine::presets::patterns::current(&h.state().session).or(h.state().session.patterns.items.first()).expect("a pattern");
    let expected = crate::panels::options_bar::fill::pattern_tip(held);
    assert_eq!(tip(&h, SWATCH).as_deref(), Some(expected.as_str()));
}

#[test]
fn a_defined_patterns_tooltip_names_its_size_and_mode() {
    let mut app = app();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 10})).unwrap();
    let made = app.run("edit.definePattern", json!({"name": "Quad", "rect": [0, 0, 20, 10]})).unwrap()["pattern"].clone();
    app.run("pattern.presets.select", json!({"pattern": made})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let h = bar_with(app);
    assert_eq!(tip(&h, SWATCH).as_deref(), Some("Quad (20 by 10 pixels, RGB mode)"));
}

#[test]
fn a_pick_changes_the_swatch_and_the_next_strokes_pattern() {
    let mut h = bar_with(app());
    let before = current(&h);
    let target = if before.as_deref() == Some("Dots") { "Bricks" } else { "Dots" };
    pick(&mut h, target);
    h.run_steps(3);
    assert_eq!(current(&h).as_deref(), Some(target));
    let id = crate::retouch_ui::pattern_stamp_pattern_id(h.state()).unwrap();
    let params = crate::tools::retouch_ui::pattern_stamp_params(h.state(), &[[1.0, 1.0, 1.0]]);
    assert_eq!(params["pattern"], json!(id), "the next stroke paints the picked pattern");
    assert!(tip(&h, SWATCH).is_some_and(|t| t.starts_with(target)), "the swatch shows the pick");
}

#[test]
fn a_pick_leaves_an_active_pattern_fill_layer_alone() {
    let mut app = app();
    app.run("pattern.presets.select", json!({"pattern": "Bricks"})).unwrap();
    app.run("pattern.presets.apply", json!({})).unwrap();
    let steps = app.session.active().unwrap().history.entries().len();
    let mut h = bar_with(app);
    pick(&mut h, "Dots");
    assert_eq!(current(&h).as_deref(), Some("Dots"));
    let shared = photocraft_engine::presets::patterns::current(&h.state().session).map(|p| p.display_name().to_owned());
    assert_eq!(shared.as_deref(), Some("Bricks"), "the pick is the tool's own and leaves the shared selection");
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "the document is not edited");
}
