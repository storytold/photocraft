//! #18994: Preferences › Guides, Grid & Slices › Hover layer bounds. The three settings exist with
//! the reference's defaults, the width is held to 0.5-3 px on both paths that write it (the command
//! and a hand-edited settings file), both colours validate as colours, the two settings nothing
//! draws with stay hidden from the page, and the colour the rollover outline looks up is Line Color
//! and never Panel Color. The look-up is what these tests drive; the pixel the shared framework
//! strokes with it is not pinned here.

use photocraft_engine::prefs::{GuidesGridAndSlices, is_hidden, parse_prefs_json, range};
use serde_json::json;

use super::{hover_line_rgb, target};
use crate::PhotocraftApp;

const LINE: &str = "guidesGridAndSlices.hoverLineColor";
const WIDTH: &str = "guidesGridAndSlices.hoverLineWidth";
const PANEL: &str = "guidesGridAndSlices.hoverPanelColor";

/// A document with one painted layer at 8,8-24,24 and an empty layer on top, the Move tool current.
fn app_with_hover_target() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(8, 8, 24, 24), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.ui.tool = crate::state::Tool::Move;
    app
}

/// Whether the engine accepts `value` for the preference `path`.
fn set_pref(app: &mut PhotocraftApp, path: &str, value: serde_json::Value) -> bool {
    app.session.execute("prefs.set", json!({"path": path, "value": value})).is_ok()
}

#[test]
fn hover_layer_bounds_defaults_are_the_reference_ones() {
    let g = GuidesGridAndSlices::default();
    assert_eq!(g.hover_line_color, "#4a84ff", "Line Color: Light Blue");
    assert_eq!(g.hover_panel_color, "#4a84ff", "Panel Color: Light Blue");
    assert_eq!(g.hover_line_width, 1.0, "width: 1 px");
}

#[test]
fn hover_line_width_range_is_the_measured_half_pixel_to_three() {
    assert_eq!(range(WIDTH), Some((0.5, 3.0)), "the width takes 0.5-3 px");
}

#[test]
fn hover_line_width_outside_the_range_is_refused_and_a_value_inside_is_stored() {
    let mut app = app_with_hover_target();
    for rejected in [0.0, 0.25, 3.5, 99.0] {
        assert!(!set_pref(&mut app, WIDTH, json!(rejected)), "{rejected} px is refused");
        assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_width, 1.0, "{rejected} px changed nothing");
    }
    assert!(set_pref(&mut app, WIDTH, json!(1.5)), "1.5 px is accepted");
    assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_width, 1.5, "1.5 px is kept as typed");
    assert!(set_pref(&mut app, WIDTH, json!(0.5)), "the low end is accepted");
    assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_width, 0.5, "the low end is kept");
    assert!(set_pref(&mut app, WIDTH, json!(3.0)), "the high end is accepted");
    assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_width, 3.0, "the high end is kept");
}

/// The other path into the model: a hand-edited settings file. The width is held to the range there
/// too, and a colour that is no `#rrggbb` keeps its default and is named as invalid.
#[test]
fn a_hand_edited_settings_file_clamps_the_width_and_keeps_the_default_for_a_bad_colour() {
    let text = r##"{"version":3,"guidesGridAndSlices":{"hoverLineColor":"zzzzzz","hoverLineWidth":99,"hoverPanelColor":"#ffff4a"}}"##;
    let (saved, invalid) = parse_prefs_json(text).unwrap();
    let g = &saved.prefs.guides_grid_and_slices;
    assert_eq!(g.hover_line_width, 3.0, "99 in the file lands on the high end, not on 99");
    assert_eq!(g.hover_line_color, "#4a84ff", "a colour that is no #rrggbb keeps the default");
    assert!(invalid.iter().any(|p| p.path() == LINE), "{LINE} is reported: {invalid:?}");
    assert_eq!(g.hover_panel_color, "#ffff4a", "a good colour in the file is kept");
    let low = r#"{"version":3,"guidesGridAndSlices":{"hoverLineWidth":0.1}}"#;
    let (saved, _) = parse_prefs_json(low).unwrap();
    assert_eq!(saved.prefs.guides_grid_and_slices.hover_line_width, 0.5, "0.1 in the file lands on the low end");
}

#[test]
fn hover_colors_are_color_paths_and_only_a_hex_value_is_stored() {
    assert!(photocraft_engine::prefs::is_color(LINE), "Line Color is a colour row");
    assert!(photocraft_engine::prefs::is_color(PANEL), "Panel Color is a colour row");
    let mut app = app_with_hover_target();
    assert!(!set_pref(&mut app, LINE, json!("nonsense")), "text that is no colour is refused");
    assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_color, "#4a84ff", "the refused entry changed nothing");
    assert!(set_pref(&mut app, LINE, json!("#ff4a4a")), "Light Red is accepted");
    assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_color, "#ff4a4a", "Light Red stores as #ff4a4a");
}

/// Line Color draws the outline today, so it shows on the page; the width and the row tint have no
/// consumer yet (the shared outline takes no host line width, the Layers row no host tint colour), so
/// the page hides them until that framework change lands.
#[test]
fn only_the_line_color_row_shows_on_the_preferences_page() {
    assert!(!is_hidden(LINE), "Line Color is read and therefore shown");
    assert!(is_hidden(WIDTH), "the width is stored but nothing draws with it: hidden");
    assert!(is_hidden(PANEL), "Panel Color is stored but nothing tints with it: hidden");
}

#[test]
fn the_outline_looks_up_line_color_light_blue_by_default() {
    let app = app_with_hover_target();
    assert_eq!(hover_line_rgb(&app), [0x4a, 0x84, 0xff], "the default Line Color is Light Blue #4A84FF");
}

#[test]
fn the_outline_looks_up_light_red_as_ff4a4a() {
    let mut app = app_with_hover_target();
    assert!(set_pref(&mut app, LINE, json!("#ff4a4a")), "Light Red is accepted");
    assert_eq!(hover_line_rgb(&app), [0xff, 0x4a, 0x4a], "Light Red gives #FF4A4A");
}

#[test]
fn the_outline_looks_up_never_panel_color() {
    let mut app = app_with_hover_target();
    assert!(set_pref(&mut app, LINE, json!("#ff4a4a")), "Light Red is accepted");
    assert!(set_pref(&mut app, PANEL, json!("#ffff4a")), "Panel Color Yellow is accepted");
    assert_eq!(hover_line_rgb(&app), [0xff, 0x4a, 0x4a], "the outline follows Line Color");
    assert_ne!(hover_line_rgb(&app), [0xff, 0xff, 0x4a], "Panel Color never tints the canvas outline");
}

#[test]
fn a_saved_line_width_is_stored_and_the_outline_bounds_stay_the_same() {
    let mut app = app_with_hover_target();
    let before = target(&mut app, Some([10.5, 12.0]), false, false);
    assert_eq!(before, Some(photocraft_geom::Rect::new(8, 8, 24, 24)), "the painted layer is outlined");
    for width in [0.5, 3.0] {
        assert!(set_pref(&mut app, WIDTH, json!(width)), "{width} px is accepted");
        assert_eq!(app.session.prefs().guides_grid_and_slices.hover_line_width, width, "{width} px is stored");
        assert_eq!(target(&mut app, Some([10.5, 12.0]), false, false), before, "the width changes nothing the outline shows");
    }
}
