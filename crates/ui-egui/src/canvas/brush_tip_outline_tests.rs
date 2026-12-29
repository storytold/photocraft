//! #16826: Preferences › Cursors › Brush Tip Outline sets how thick the brush tip's ring is drawn (Thin, Normal, Bold,
//! Extra Bold; Bold by default). The ring's pixel widths are the framework's (`OutlineWeight`); here the setting, its
//! dropdown and which cursors take it.

use craft::behavior::{Cursor, OutlineWeight, PaintedCursor};
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{BrushTipOutlineWeight, Cursors};
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The stored values in the dropdown's order, with the weight each draws.
const VALUES: [(&str, OutlineWeight); 4] =
    [("thin", OutlineWeight::Thin), ("normal", OutlineWeight::Normal), ("bold", OutlineWeight::Bold), ("extraBold", OutlineWeight::ExtraBold)];

fn set(h: &mut H, values: serde_json::Value) {
    h.state_mut().run("prefs.set", json!({ "values": values })).unwrap();
}

/// The tool cursor over the canvas, after a move so it is drawn fresh, with `mods` held.
fn tool_cursor(h: &mut H, mods: Modifiers) -> Cursor {
    hover(h, 90.0, 150.0, mods);
    hover(h, 100.0, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()).expect("the tool cursor over the canvas")
}

/// The weight of a circle or an outline; `None` for any other pointer.
fn weight(cursor: &Cursor) -> Option<OutlineWeight> {
    match cursor {
        Cursor::Painted(PaintedCursor::Circle { weight, .. } | PaintedCursor::Outline { weight, .. }) => Some(*weight),
        _ => None,
    }
}

#[test]
fn the_setting_defaults_to_bold_loads_old_files_and_takes_only_its_four_values() {
    let mut session = photocraft_engine::Session::new();
    assert_eq!(session.prefs().cursors.brush_tip_outline, BrushTipOutlineWeight::Bold);
    // A preferences file from before the setting loads with the default.
    let mut old = serde_json::to_value(Cursors::default()).unwrap();
    old.as_object_mut().unwrap().remove("brushTipOutline");
    let loaded: Cursors = serde_json::from_value(old).unwrap();
    assert_eq!(loaded.brush_tip_outline, BrushTipOutlineWeight::Bold);
    for (value, _) in VALUES {
        session.execute("prefs.set", json!({"values": {"cursors.brushTipOutline": value}})).unwrap();
        assert_eq!(serde_json::to_value(session.prefs().cursors.brush_tip_outline).unwrap(), value);
    }
    for wrong in [json!("heavy"), json!(2), json!(null), json!("Thin")] {
        assert!(session.execute("prefs.set", json!({"values": {"cursors.brushTipOutline": wrong.clone()}})).is_err(), "{wrong} is refused");
        assert_eq!(session.prefs().cursors.brush_tip_outline, BrushTipOutlineWeight::ExtraBold, "{wrong} leaves the setting as it was");
    }
}

/// The ring of a round tip and the outline of a shaped tip take the chosen weight; the sample target, a small circle of
/// its own, keeps its look.
#[test]
fn the_brush_tip_ring_and_a_shaped_tip_outline_take_the_chosen_weight() {
    let mut h = harness(Tool::Brush);
    // A tip wide enough to draw its outline rather than the small-tip crosshair.
    h.state_mut().session.tools.brush.size = 40.0;
    let shown = tool_cursor(&mut h, Modifiers::NONE);
    assert_eq!(weight(&shown), Some(OutlineWeight::Bold), "Bold by default: {shown:?}");
    set(&mut h, json!({"cursors.brushTipOutline": "thin"}));
    let shown = tool_cursor(&mut h, Modifiers::NONE);
    assert!(matches!(shown, Cursor::Painted(PaintedCursor::Circle { .. })), "a round tip is a circle: {shown:?}");
    assert_eq!(weight(&shown), Some(OutlineWeight::Thin));
    // A flattened tip is traced, not a circle.
    h.state_mut().session.tools.brush.roundness = 0.4;
    let shown = tool_cursor(&mut h, Modifiers::NONE);
    assert!(matches!(shown, Cursor::Painted(PaintedCursor::Outline { .. })), "a flattened tip is an outline: {shown:?}");
    assert_eq!(weight(&shown), Some(OutlineWeight::Thin));

    h.state_mut().ui.tool = Tool::Healing;
    let shown = tool_cursor(&mut h, Modifiers::ALT);
    assert_eq!(weight(&shown), Some(OutlineWeight::ExtraBold), "the sample target: {shown:?}");
}

fn prefs_harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        crate::prefs_ui::open_preferences(&mut app, "cursors");
        app
    });
    h.run_steps(5);
    h
}

const LABEL: &str = "Brush Tip Outline";

fn shown_value(h: &H) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, LABEL).accesskit_node().value().map(|v| v.to_string())
}

/// The Cursors page has the dropdown in Painting Cursors, below the radios, with the four entries in order, Bold
/// picked; it stays enabled under Standard, which draws no outline, and a pick is saved by Apply.
#[test]
fn the_cursors_page_has_the_dropdown_with_four_entries_in_order() {
    let mut h = prefs_harness();
    let painting = h.get_by_role_and_label(Role::Group, "Painting Cursors");
    let select = painting.get_by_role_and_label(Role::ComboBox, LABEL);
    assert!(select.rect().top() > painting.get_by_role_and_label(Role::RadioButton, "Full Size Brush Tip").rect().bottom(), "below the radios");
    assert_eq!(shown_value(&h).as_deref(), Some("Bold"));
    h.get_by_role_and_label(Role::Group, "Painting Cursors").get_by_role_and_label(Role::RadioButton, "Standard").click();
    h.run_steps(3);
    assert!(!h.get_by_role_and_label(Role::ComboBox, LABEL).accesskit_node().is_disabled(), "enabled under Standard");
    h.get_by_role_and_label(Role::ComboBox, LABEL).click();
    h.run_steps(2);
    let entries: Vec<_> =
        ["Thin", "Normal", "Bold", "Extra Bold"].into_iter().map(|label| h.get_by_role_and_label(Role::ListBoxOption, label).rect().center().y).collect();
    assert!(entries.windows(2).all(|pair| pair[0] < pair[1]), "Thin, Normal, Bold, Extra Bold from the top: {entries:?}");
    h.get_by_role_and_label(Role::ListBoxOption, "Thin").click();
    h.run_steps(3);
    assert_eq!(shown_value(&h).as_deref(), Some("Thin"), "the dropdown keeps the pick");
    crate::prefs_ui::apply_window(h.state_mut()).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.prefs().cursors.brush_tip_outline, BrushTipOutlineWeight::Thin);
}

#[test]
fn the_brush_cursor_lengthens_with_the_dab_under_brush_projection() {
    // #28480: a 41 px dab is 51 px long at 45 degrees, along the lean (here right and down in y-down space).
    let mut brush = photocraft_paint::BrushSettings { size: 41.0, ..Default::default() };
    brush.shape_dynamics.enabled = true;
    brush.shape_dynamics.brush_projection = true;
    let pose = |tilt: [f32; 2]| {
        let mut pen = craft::behavior::PointerSample::new(1.0);
        pen.tilt = tilt.map(f32::to_radians);
        crate::tools::brush_cursor::pose(&brush, Some(pen), 0.0)
    };
    let right = pose([45.0, 0.0]);
    assert!((right.x_axis.length() * 41.0 - 51.0).abs() < 1.0 && (right.y_axis.length() - 1.0).abs() < 1e-6, "{right:?}");
    let diagonal = pose([45.0, 45.0]);
    assert!((diagonal.x_axis + diagonal.y_axis).length() > (diagonal.x_axis - diagonal.y_axis).length() * 1.2, "{diagonal:?}");
}
