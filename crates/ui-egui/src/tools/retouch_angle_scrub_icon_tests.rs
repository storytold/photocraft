//! #21520: the Retouch Angle fields that build their side label directly, Smudge/Color Replacement
//! (`retouch_ui/bar/tone.rs`) and the Healing Brush (`retouch_ui/bar/heal.rs`), show the angle glyph
//! in the field's leading slot, and dragging it scrubs the tool's own brush angle.

use craft::ui::contract::InsideLabel;
use craft::ui::testing::pointer::{moved, part_rect_of_node, press, release};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 100 x 60 document with `tool` active and its brush at angle 0.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({ "width": 100, "height": 60 })).unwrap();
    app.ui.tool = tool;
    app.session.tools.brush.angle = 0.0;
    app
}

/// The options bar of `app`, rendered through the real host.
fn bar(app: Box<PhotocraftApp>) -> H {
    let mut h =
        Harness::builder().with_size(vec2(1600.0, 200.0)).with_context(app.ctx().clone()).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// The number field whose accessible name is `label`, with or without its caption's colon.
fn field<'a>(h: &'a H, label: &str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
}

/// The inside glyph the named field draws, and the whole field, or `None` when the field has no
/// inside part at all.
fn glyph(h: &H, label: &str) -> Option<(egui::Rect, egui::Rect)> {
    let field = field(h, label)?;
    let rect = field.rect();
    let (node, _) = field.accesskit_node().locate();
    let part = part_rect_of_node(h.state().ctx(), node, InsideLabel::PART)?;
    Some((part, rect))
}

/// Drags from `from` by `by` points right, hovering before pressing and moving across four frames as
/// the shared scrub trial does.
fn scrub(h: &mut H, from: egui::Pos2, by: egui::Vec2) {
    h.event(moved(from));
    h.run_steps(1);
    h.event(press(from));
    h.run_steps(1);
    for step in 1..=4 {
        h.event(moved(from + by * (step as f32 / 4.0)));
        h.run_steps(1);
    }
    h.event(release(from + by));
    h.run_steps(2);
}

#[test]
fn the_smudge_angle_glyph_is_inside_the_field_and_scrubs_it() {
    let mut h = bar(app(Tool::Smudge));
    let (glyph, field) = glyph(&h, "Angle").expect("the Smudge Angle field has an inside glyph");
    assert!(glyph.center().x < field.center().x, "the Smudge glyph is before the number");
    scrub(&mut h, glyph.center(), vec2(24.0, 0.0));
    assert!(h.state().session.tools.brush.angle > 0.0, "dragging the Smudge glyph raises the angle: {}", h.state().session.tools.brush.angle);
}

#[test]
fn the_healing_brush_angle_glyph_is_inside_the_field_and_scrubs_it() {
    let mut h = bar(app(Tool::Healing));
    let (glyph, field) = glyph(&h, "Angle").expect("the Healing Brush Angle field has an inside glyph");
    assert!(glyph.center().x < field.center().x, "the Healing Brush glyph is before the number");
    scrub(&mut h, glyph.center(), vec2(24.0, 0.0));
    assert!(h.state().session.tools.brush.angle > 0.0, "dragging the Healing Brush glyph raises the angle: {}", h.state().session.tools.brush.angle);
}
