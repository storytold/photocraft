//! #12532: the Paint Bucket's options bar shows the chosen pattern as a swatch after the Source
//! dropdown, greyed while the Source is Foreground, with a tooltip naming the pattern and its size.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn bar(pattern_source: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 8})).unwrap();
    let made = app.run("edit.definePattern", json!({"name": "Swatchy", "rect": [0, 0, 12, 8]})).unwrap()["pattern"].clone();
    app.run("pattern.presets.select", json!({"pattern": made})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::PaintBucket;
    app.ui.tool_options.bucket_fill_pattern = pattern_source;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// The x of the swatch (a picker named "Patterns") and whether it is greyed.
fn swatch(h: &Harness<'static, Box<PhotocraftApp>>) -> (f32, bool) {
    let n = h.query_all_by_label("Patterns").find(|n| n.accesskit_node().role() != Role::Label).expect("the pattern swatch on the bar");
    (n.rect().center().x, n.accesskit_node().is_disabled())
}

#[test]
fn the_swatch_follows_the_source_dropdown_and_is_greyed_for_foreground() {
    let foreground = bar(false);
    let (x, greyed) = swatch(&foreground);
    assert!(greyed, "inert while the Source is Foreground");
    let source = foreground.query_all_by_label("Source").next().expect("the Source dropdown").rect().center().x;
    assert!(x > source, "the swatch comes after the Source dropdown");
    assert!(!swatch(&bar(true)).1, "active while the Source is Pattern");
}

#[test]
fn the_tooltip_names_the_pattern_and_its_size() {
    let app = bar(true);
    let p = photocraft_engine::presets::patterns::current(&app.state().session).or(app.state().session.patterns.items.first()).expect("a pattern");
    let tip = crate::panels::options_bar::fill::pattern_tip(p);
    assert!(tip.contains(p.display_name()) && tip.contains("12") && tip.contains('8'), "{tip}");
}

#[test]
fn reset_tool_sets_foreground_and_keeps_the_chosen_pattern() {
    let mut h = bar(true);
    let chosen = photocraft_engine::presets::patterns::current(&h.state().session).map(|p| p.id.clone());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(3);
    assert!(!h.state().ui.tool_options.bucket_fill_pattern);
    assert_eq!(photocraft_engine::presets::patterns::current(&h.state().session).map(|p| p.id.clone()), chosen);
    assert!(swatch(&h).1, "greyed again");
}

#[test]
fn the_tooltip_keeps_a_placeholder_written_in_the_pattern_name() {
    let mut p = photocraft_engine::Session::new().patterns.items[0].clone();
    p.name = "Tile {w}".into();
    p.width = 12;
    p.source_mode = None;
    let tip = crate::panels::options_bar::fill::pattern_tip(&p);
    assert!(tip.starts_with("Tile {w} "), "{tip}");
}

#[test]
fn picking_a_bucket_pattern_leaves_the_active_pattern_fill_layer_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    app.run("pattern.presets.select", json!({"pattern": "Bricks"})).unwrap();
    app.run("pattern.presets.apply", json!({})).unwrap();
    let steps = app.session.active().unwrap().history.entries().len();
    crate::panels::options_bar::fill::select_bucket_pattern(&mut app, "Dots");
    assert_eq!(photocraft_engine::presets::patterns::current(&app.session).map(|p| p.display_name().to_owned()).as_deref(), Some("Dots"));
    assert_eq!(app.session.active().unwrap().history.entries().len(), steps, "the document is not edited");
}

/// #36338: Delete from a pattern row's context menu in the top Options bar pattern dropdown must
/// remove the pattern from the library, just like the Patterns panel does.
#[test]
fn deleting_from_options_bar_pattern_dropdown_removes_pattern() {
    let mut h = bar(true);
    assert!(h.state().session.patterns.items.iter().any(|p| p.display_name() == "Swatchy"));
    let swatch = h.query_all_by_label("Patterns").find(|n| n.accesskit_node().role() != Role::Label).expect("pattern swatch");
    swatch.click();
    h.run_steps(4);
    let row = h.query_all_by_label("Swatchy").next().expect("Swatchy row in dropdown");
    let pos = row.rect().center();
    h.event(egui::Event::PointerMoved(pos));
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(4);
    let delete = h.query_all_by_label("Delete").next().expect("Delete context menu item");
    delete.click();
    h.run_steps(4);
    assert!(!h.state().session.patterns.items.iter().any(|p| p.display_name() == "Swatchy"), "Swatchy must be deleted from the pattern library");
}
