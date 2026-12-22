//! #27447: after Reset Tool with the Brush, Scattering, Texture, Dual Brush and Color Dynamics are off and hold the
//! measured values; the texture starts with the first pattern of the library.

use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::BrushSettings;
use photocraft_engine::brush_cmds::{remembered_settings, restored_settings};
use photocraft_engine::paint::{Control, MaskMode, Pattern};
use photocraft_engine::preset_store::PresetStoreExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    crate::tool_memory::select(&mut app, tool);
    crate::paint_mouse::sync_tool_brush(&mut app);
    app
}

fn reset(app: &mut PhotocraftApp) -> BrushSettings {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "tool.reset", json!({})).unwrap();
    (*app.session.tools.brush).clone()
}

#[test]
fn reset_tool_leaves_the_four_sections_off_with_the_measured_values() {
    let mut app = app(Tool::Brush);
    app.run(
        "tools.setBrush",
        json!({"brush": {"scattering": {"enabled": true, "count": 7}, "texture": {"enabled": true, "scale": 3}, "dualBrush": {"enabled": true}, "colorDynamics": {"enabled": true}}}),
    )
    .unwrap();
    let b = reset(&mut app);
    assert!(!b.scattering.enabled && !b.texture.enabled && !b.dual_brush.enabled && !b.color_dynamics.enabled, "all four sections are off");

    let s = &b.scattering;
    assert_eq!((s.scatter.jitter, s.scatter.control, s.both_axes), (0.3, Control::Off, false), "Scatter 30 %");
    assert_eq!((s.count, s.count_jitter.jitter, s.count_jitter.control), (1, 0.0, Control::Off));

    let t = &b.texture;
    assert_eq!((t.invert, t.scale, t.brightness, t.contrast), (false, 1.0, 0.0, 0.0));
    assert_eq!((t.each_tip, t.mode, t.depth), (true, MaskMode::Height, 1.0), "Texture Each Tip on, Mode Height, Depth 100 %");
    assert_eq!((t.depth_jitter.jitter, t.depth_jitter.control), (0.0, Control::Off));

    let d = &b.dual_brush;
    assert_eq!((d.mode, d.flip, d.size), (MaskMode::ColorBurn, true, 25.0), "Mode Color Burn, Flip on, 25 px");
    assert_eq!((d.spacing, d.scatter, d.both_axes, d.count), (0.25, 0.0, false, 1));
    assert_eq!(d.tip, BrushSettings::default().dual_brush.tip, "the round tip stays: which 25 px tip it is was not measured");

    let c = &b.color_dynamics;
    assert_eq!((c.per_tip, c.fg_bg.jitter, c.fg_bg.control), (false, 0.0, Control::Off), "Apply Per Tip off");
    assert_eq!((c.hue_jitter, c.saturation_jitter, c.brightness_jitter, c.purity), (0.0, 0.0, 0.0, 0.0));
}

#[test]
fn reset_tool_gives_the_texture_the_first_pattern_of_the_library() {
    let mut app = app(Tool::Brush);
    let ids: Vec<String> = app.session.patterns.items.iter().map(|p| p.id.clone()).collect();
    assert!(ids.len() > 1, "the built-in patterns are in the library");
    let first = reset(&mut app);
    assert_eq!(first.texture.pattern_id.as_ref(), Some(&ids[0]));
    assert!(matches!(first.texture.pattern, Pattern::Tile(_)), "with that pattern's pixels");

    // The library's order decides, not a fixed built-in.
    let mut kept = app.session.patterns.items.clone();
    kept.remove(0);
    app.session.patterns.items = kept;
    let second = reset(&mut app);
    assert_eq!(second.texture.pattern_id.as_ref(), Some(&ids[1]));
    assert_ne!(second.texture.pattern, first.texture.pattern, "another pattern, other pixels");
}

#[test]
fn reset_tool_with_an_empty_library_keeps_the_generated_pattern() {
    let mut app = app(Tool::Brush);
    app.session.patterns.items = Default::default();
    let texture = reset(&mut app).texture;
    assert_eq!((texture.pattern, texture.pattern_id), (BrushSettings::default().texture.pattern, None));
}

#[test]
fn reset_tool_with_another_painting_tool_keeps_its_section_values() {
    for tool in [Tool::Pencil, Tool::Eraser, Tool::CloneStamp, Tool::MixerBrush] {
        let (b, d) = (reset(&mut app(tool)), BrushSettings::default());
        assert_eq!((b.scattering, b.texture), (d.scattering, d.texture), "{tool:?}");
        assert_eq!((b.dual_brush, b.color_dynamics), (d.dual_brush, d.color_dynamics), "{tool:?}");
    }
}

/// A saved brush without these values reads them from the general defaults, which stay as they were.
#[test]
fn a_saved_brush_that_lacks_the_values_loads_as_before() {
    let saved = json!({"scattering": {"enabled": true}, "texture": {"enabled": true}, "dualBrush": {"enabled": true}, "colorDynamics": {"enabled": true}});
    let b: BrushSettings = serde_json::from_value(saved).unwrap();
    assert_eq!(b.scattering.scatter.jitter, 0.0);
    assert_eq!((b.texture.each_tip, b.texture.mode, b.texture.pattern_id), (false, MaskMode::Multiply, None));
    assert_eq!((b.dual_brush.mode, b.dual_brush.flip, b.dual_brush.size), (MaskMode::Multiply, false, 20.0));
    assert!(b.color_dynamics.per_tip);
}

#[test]
fn scattering_turned_on_after_a_reset_moves_the_dabs_off_the_line() {
    use photocraft_engine::paint::{Stroke, StrokePoint, dabs};
    let mut b = reset(&mut app(Tool::Brush));
    let off_line = |brush: &BrushSettings| {
        let points = vec![StrokePoint::new(10.0, 50.0, 1.0), StrokePoint::new(210.0, 50.0, 1.0)];
        dabs(&Stroke { brush: brush.clone(), points }).iter().filter(|d| (d.center.y - 50.0).abs() > 0.2).count()
    };
    assert_eq!(off_line(&b), 0, "with Scattering off every dab is on the line");
    b.scattering.enabled = true;
    assert!(off_line(&b) > 5, "turning the section on scatters the dabs: {}", off_line(&b));
}

#[test]
fn minimum_depth_is_greyed_only_while_nothing_varies_the_depth() {
    let after_reset = reset(&mut app(Tool::Brush));
    assert!(minimum_depth_greyed(&after_reset), "as after a reset: Depth Jitter 0 %, Control Off");
    let mut jitter = after_reset.clone();
    jitter.texture.depth_jitter.jitter = 0.2;
    assert!(!minimum_depth_greyed(&jitter), "with a jitter");
    let mut control = after_reset;
    control.texture.depth_jitter.control = Control::PenPressure;
    assert!(!minimum_depth_greyed(&control), "with a control");
}

/// Whether the Texture page, drawn with `brush`, greys Minimum Depth.
fn minimum_depth_greyed(brush: &BrushSettings) -> bool {
    let mut ready = false;
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(340.0, 1400.0)).build_ui_state(
        move |ui, (app, brush): &mut (Box<PhotocraftApp>, BrushSettings)| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), crate::theme::AppTheme::pro_medium());
                ready = true;
                return;
            }
            crate::brush_sections::section_body(app, ui, brush, 3, Tool::Brush);
        },
        (app, brush.clone()),
    );
    h.run_steps(3);
    let field = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Minimum Depth"));
    field.expect("the Minimum Depth field").accesskit_node().is_disabled()
}

/// Puts a pattern of 128 by 128 px first in the library: too large to go into the preferences.
fn put_a_large_pattern_first(app: &mut PhotocraftApp) {
    let mut surface = photocraft_raster::Surface::new(app.session.patterns.items[0].surface.format());
    let channels = surface.channels();
    for (x, y) in (0..128).flat_map(|y| (0..128).map(move |x| (x, y))) {
        surface.write_pixel(x, y, &vec![((x + y) % 2) as f32; channels]);
    }
    app.session.patterns.items.insert(0, photocraft_doc::pattern::Pattern::new("Large", surface, 128, 128));
}

#[test]
fn the_brush_is_remembered_after_a_reset_with_a_large_first_pattern() {
    let mut app = app(Tool::Brush);
    put_a_large_pattern_first(&mut app);
    let b = reset(&mut app);
    assert!(matches!(&b.texture.pattern, Pattern::Tile(tile) if tile.width == 128), "the reset took the large pattern");
    for enabled in [false, true] {
        let mut b = b.clone();
        b.texture.enabled = enabled;
        let saved = remembered_settings(&b).unwrap_or_else(|| panic!("a library pattern is remembered by its id (texture on: {enabled})"));
        assert!(saved.to_string().len() < 20_000, "the large tile is not written into the preferences (texture on: {enabled})");
        assert_eq!(restored_settings(&app.session, &saved), Some(b), "the whole brush comes back, the tile from the library (texture on: {enabled})");
    }
}

#[test]
fn a_large_tile_that_names_no_library_pattern_is_left_out_only_while_the_texture_is_off() {
    let mut app = app(Tool::Brush);
    put_a_large_pattern_first(&mut app);
    let mut b = reset(&mut app);
    b.texture.pattern_id = None;
    let saved = remembered_settings(&b).expect("the texture is off, so its pattern is no reason to forget the brush");
    let mut expected = b.clone();
    expected.texture.pattern = BrushSettings::default().texture.pattern;
    assert_eq!(restored_settings(&app.session, &saved), Some(expected), "everything but the pattern comes back");
    b.texture.enabled = true;
    assert_eq!(remembered_settings(&b), None, "with the texture on the brush saved before stands");
}

#[test]
fn a_remembered_library_pattern_that_is_not_loaded_yet_comes_back_when_it_is() {
    let mut app = app(Tool::Brush);
    put_a_large_pattern_first(&mut app);
    let b = reset(&mut app);
    let saved = remembered_settings(&b).unwrap();
    let held = app.session.patterns.items.remove(0);
    let waiting = restored_settings(&app.session, &saved).unwrap();
    assert!(matches!(waiting.texture.pattern, Pattern::Procedural { .. }) && waiting.texture.pattern_id.as_deref() == Some(held.id.as_str()));
    app.session.patterns.items.insert(0, held);
    let mut loaded = waiting;
    app.session.load_brush_tips(&mut loaded).unwrap();
    assert_eq!(loaded, b);
}
