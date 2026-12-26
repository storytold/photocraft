//! #27447: after Reset Tool with the Brush, Scattering, Texture, Dual Brush and Color Dynamics are off and hold the
//! measured values; the texture starts with the first pattern of the library.

use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::BrushSettings;
use photocraft_engine::brush_cmds::{merge_brush, remembered_settings, resolve_brush, restored_settings};
use photocraft_engine::paint::{Control, MaskMode, Pattern, PatternStyle, Texture};
use photocraft_engine::prefs::SavedPrefsExt;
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

/// The tools that start with the Brush's settings when they are first picked after it.
const START_WITH_THE_BRUSH: [Tool; 7] =
    [Tool::MixerBrush, Tool::PatternStamp, Tool::Blur, Tool::Sharpen, Tool::ColorReplacement, Tool::SpotHealing, Tool::Remove];

/// The other tools' sections weren't measured. A tool that starts with the Brush's settings gets the general values, as
/// before, of each section that is still as the reset left it.
#[test]
fn a_tool_first_picked_after_the_reset_takes_over_only_the_sections_that_were_changed() {
    let sections = |b: &BrushSettings| [json!(b.scattering), json!(b.texture), json!(b.dual_brush), json!(b.color_dynamics)];
    let general = sections(&BrushSettings::default());
    let edits = [
        json!({"size": 40.0}),
        json!({"scattering": {"count": 3}}),
        json!({"texture": {"scale": 2.0}}),
        json!({"dualBrush": {"flip": false}}),
        json!({"colorDynamics": {"purity": 0.5}}),
    ];
    for tool in START_WITH_THE_BRUSH {
        for (edited, patch) in edits.iter().enumerate() {
            let mut app = app(Tool::Brush);
            reset(&mut app);
            app.run("tools.setBrush", json!({"brush": patch})).unwrap();
            let brush = sections(&app.session.tools.brush);
            crate::tool_memory::select(&mut app, tool);
            crate::paint_mouse::sync_tool_brush(&mut app);
            for (n, section) in sections(&app.session.tools.brush).iter().enumerate() {
                let expected = if n + 1 == edited { &brush[n] } else { &general[n] };
                assert_eq!(section, expected, "{tool:?} after {patch}");
            }
        }
    }
}

/// A pattern picked on the Texture page is a change, also while Texture is off. The one that Reset Tool gives is none, and
/// neither is the generated one of a Brush first used without a reset.
#[test]
fn a_tool_first_picked_after_the_brush_takes_over_a_picked_pattern() {
    let first_pick = |app: &mut PhotocraftApp, tool: Tool| {
        crate::tool_memory::select(app, tool);
        crate::paint_mouse::sync_tool_brush(app);
        app.session.tools.brush.texture.clone()
    };
    for tool in START_WITH_THE_BRUSH {
        for from_the_library in [true, false] {
            let mut app = app(Tool::Brush);
            let before = reset(&mut app);
            let mut after = before.clone();
            (after.texture.pattern, after.texture.pattern_id) = if from_the_library {
                let picked = &app.session.patterns.items[1];
                (Pattern::Tile(photocraft_engine::pattern_cmds::library_brush_tile(&app.session, picked)), Some(picked.id.clone()))
            } else {
                (Pattern::Procedural { style: PatternStyle::Canvas, size: 128, seed: 1 }, None)
            };
            crate::brush_panel::commit(&mut app, &before, &after);
            assert!(!after.texture.enabled);
            assert_eq!(first_pick(&mut app, tool), after.texture, "{tool:?}, from the library: {from_the_library}");
        }
        // The first pattern of the library, picked on that Brush with Texture off, is not the one a reset gives: it is
        // taken over.
        let mut never_reset = app(Tool::Eraser);
        never_reset.ui.tool_brushes.clear();
        first_pick(&mut never_reset, Tool::Brush);
        let before = (*never_reset.session.tools.brush).clone();
        let mut after = before.clone();
        let picked = &never_reset.session.patterns.items[0];
        (after.texture.pattern, after.texture.pattern_id) =
            (Pattern::Tile(photocraft_engine::pattern_cmds::library_brush_tile(&never_reset.session, picked)), Some(picked.id.clone()));
        crate::brush_panel::commit(&mut never_reset, &before, &after);
        assert!(!after.texture.enabled);
        assert_eq!(first_pick(&mut never_reset, tool), after.texture, "{tool:?}, the first library pattern picked on a Brush never reset");
        // The app started with another tool's brush, so the Brush gets its own on its first use.
        let mut app = app(Tool::Eraser);
        app.ui.tool_brushes.clear();
        let first_use = first_pick(&mut app, Tool::Brush);
        assert_eq!((first_use.each_tip, first_use.pattern_id), (true, None));
        assert_eq!(first_pick(&mut app, tool), BrushSettings::default().texture, "{tool:?}");
    }
}

fn pick_tool(app: &mut PhotocraftApp, tool: Tool) {
    crate::tool_memory::select(app, tool);
    crate::paint_mouse::sync_tool_brush(app);
}

/// Picks the library's pattern `at` as the Brush's Texture page does, with Texture off.
fn pick_library_pattern(app: &mut PhotocraftApp, at: usize) -> Texture {
    let before = (*app.session.tools.brush).clone();
    let mut after = before.clone();
    let picked = &app.session.patterns.items[at];
    (after.texture.pattern, after.texture.pattern_id) =
        (Pattern::Tile(photocraft_engine::pattern_cmds::library_brush_tile(&app.session, picked)), Some(picked.id.clone()));
    crate::brush_panel::commit(app, &before, &after);
    after.texture
}

/// Once another pattern was picked, the one the reset gave is a change when it is picked again, also with no tool
/// switch in between.
#[test]
fn the_reset_pattern_picked_again_after_another_one_is_a_change() {
    for tool in START_WITH_THE_BRUSH {
        let mut app = app(Tool::Brush);
        reset(&mut app);
        pick_library_pattern(&mut app, 1);
        crate::paint_mouse::sync_tool_brush(&mut app);
        let picked = pick_library_pattern(&mut app, 0);
        pick_tool(&mut app, tool);
        assert_eq!(app.session.tools.brush.texture, picked, "{tool:?}");
    }
}

/// Two control requests can run with no frame between them.
#[test]
fn the_reset_pattern_picked_again_by_a_later_control_request_is_a_change() {
    let mut app = app(Tool::Brush);
    let library = reset(&mut app).texture;
    let ctx = app.ctx().clone();
    let (requests, rx) = std::sync::mpsc::channel();
    let mut app = app.with_control(rx);
    let other = serde_json::to_value(Pattern::default()).unwrap();
    for texture in [json!({"pattern": other}), json!({"pattern": library.pattern, "patternId": library.pattern_id})] {
        let params = json!({"command": "tools.setBrush", "params": {"brush": {"texture": texture}}});
        requests.send(crate::control::ControlRequest::new("engine.execute", params).0).unwrap();
    }
    app.drain_control(&ctx);
    assert_eq!(app.session.tools.brush.texture, library);
    pick_tool(&mut app, Tool::MixerBrush);
    assert_eq!(app.session.tools.brush.texture, library);
}

/// Quits, then starts a new app from the preferences that were written.
fn restart(mut app: Box<PhotocraftApp>) -> Box<PhotocraftApp> {
    crate::tool_memory::save_on_exit(&mut app).unwrap();
    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(&app.session.prefs_to_json()).unwrap();
    PhotocraftApp::new(session, crate::Services::default())
}

/// The pattern a reset gave is still no change after a restart, whether or not the Brush was the tool at the quit.
#[test]
fn a_restart_does_not_make_the_reset_pattern_a_change() {
    for tool in START_WITH_THE_BRUSH {
        for at_the_quit in [Tool::Brush, Tool::Eraser] {
            let mut app = app(Tool::Brush);
            reset(&mut app);
            pick_tool(&mut app, at_the_quit);
            let mut app = restart(app);
            pick_tool(&mut app, Tool::Brush);
            assert!(app.session.tools.brush.texture.pattern_id.is_some(), "the Brush's texture came back");
            pick_tool(&mut app, tool);
            assert_eq!(app.session.tools.brush.texture, BrushSettings::default().texture, "{tool:?}, {at_the_quit:?} at the quit");
        }
    }
}

/// Another pattern was picked before the quit: the one the reset gave no longer counts, so picking it again is a
/// change, also after one more restart.
#[test]
fn a_restart_forgets_the_reset_pattern_of_a_brush_with_another() {
    let mut app = app(Tool::Brush);
    reset(&mut app);
    pick_library_pattern(&mut app, 1);
    let mut app = restart(app);
    let picked = pick_library_pattern(&mut app, 0);
    let mut app = restart(app);
    pick_tool(&mut app, Tool::MixerBrush);
    assert_eq!(app.session.tools.brush.texture, picked);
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

/// The Texture page, drawn with `brush`, which it edits.
fn texture_page(app: Box<PhotocraftApp>, brush: BrushSettings) -> Harness<'static, (Box<PhotocraftApp>, BrushSettings)> {
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(340.0, 1400.0)).build_ui_state(
        move |ui, (app, brush): &mut (Box<PhotocraftApp>, BrushSettings)| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), crate::theme::AppTheme::pro_medium());
                ready = true;
                return;
            }
            crate::brush_sections::section_body(app, ui, brush, 3, Tool::Brush);
        },
        (app, brush),
    );
    h.run_steps(3);
    h
}

/// Whether the Texture page, drawn with `brush`, greys Minimum Depth.
fn minimum_depth_greyed(brush: &BrushSettings) -> bool {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let h = texture_page(app, brush.clone());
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
fn a_pattern_a_script_gives_after_the_reset_is_not_replaced_by_the_librarys() {
    let mut app = app(Tool::Brush);
    let reset = reset(&mut app);
    assert!(reset.texture.pattern_id.is_some());
    let own = Pattern::default();
    let patch = json!({"texture": {"enabled": true, "pattern": serde_json::to_value(&own).unwrap()}});
    let stroke = photocraft_engine::brush_cmds::resolve_brush(&app.session, &json!({"brush": patch.clone()}), "paint.brush").unwrap();
    app.run("tools.setBrush", json!({"brush": patch})).unwrap();
    for brush in [&stroke, &*app.session.tools.brush] {
        assert_eq!((&brush.texture.pattern, &brush.texture.pattern_id), (&own, &None));
    }
    // A change of another value keeps the library's.
    app.run(
        "tools.setBrush",
        json!({"brush": {"texture": {"pattern": serde_json::to_value(&reset.texture.pattern).unwrap(), "patternId": reset.texture.pattern_id}}}),
    )
    .unwrap();
    app.run("tools.setBrush", json!({"brush": {"texture": {"scale": 2.0}}})).unwrap();
    assert_eq!(app.session.tools.brush.texture.pattern_id, reset.texture.pattern_id);
}

/// With Protect Texture a picked preset takes the brush's pattern, so also its id: with an id of its own the library's
/// pattern would come back in its place.
#[test]
fn a_protected_texture_brings_its_pattern_and_id_to_a_picked_preset() {
    let mut app = app(Tool::Brush);
    let mut library = reset(&mut app);
    library.texture.enabled = true;
    let mut generated = BrushSettings::default();
    generated.texture.enabled = true;
    for (name, preset, current) in [("With a library pattern", &library, &generated), ("With a generated pattern", &generated, &library)] {
        app.run("brush.presets.save", json!({"name": name, "brush": preset})).unwrap();
        app.run("tools.setBrush", json!({"brush": current})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"protectTexture": true}})).unwrap();
        app.run("tools.setBrush", json!({"preset": name})).unwrap();
        let texture = &app.session.tools.brush.texture;
        assert_eq!((&texture.pattern, &texture.pattern_id), (&current.texture.pattern, &current.texture.pattern_id), "{name}");
    }
}

/// The command makes its tile in another way than the picker, so the library's must not stand in for it.
#[test]
fn a_texture_made_by_a_command_names_no_library_pattern() {
    let mut app = app(Tool::Brush);
    let id = reset(&mut app).texture.pattern_id.unwrap();
    app.run("brush.texturePattern", json!({"pattern": id})).unwrap();
    let brush = (*app.session.tools.brush).clone();
    assert_eq!(brush.texture.pattern_id, None);
    assert_eq!(restored_settings(&app.session, &remembered_settings(&brush).unwrap()), Some(brush));
}

#[test]
fn a_tool_preset_with_its_own_pattern_converts_with_that_pattern() {
    let mut app = app(Tool::Brush);
    assert!(reset(&mut app).texture.pattern_id.is_some());
    let own = Pattern::default();
    let options = json!({"brush": {"texture": {"enabled": true, "pattern": own.clone()}}});
    app.run("tool.presets.new", json!({"name": "Own pattern", "tool": "brush", "options": options})).unwrap();
    app.run("tool.presets.convertAll", json!({})).unwrap();
    let made = app.session.tools.presets.iter().find(|p| p.name == "Own pattern").unwrap();
    assert_eq!((&made.brush.texture.pattern, &made.brush.texture.pattern_id), (&own, &None));
}

/// The panel sends what changed, and a changed pattern without an id counts as nobody's.
#[test]
fn an_edit_on_the_page_leaves_the_id_with_the_pattern_it_belongs_to() {
    let mut app = app(Tool::Brush);
    let library = reset(&mut app);
    let with = |pattern: Pattern, id: Option<String>| {
        let mut b = library.clone();
        (b.texture.pattern, b.texture.pattern_id) = (pattern, id);
        b
    };
    let other_pixels = Pattern::Tile(photocraft_engine::paint::GrayTile::from_fn(4, 4, |x, _| x as f32 / 3.0));
    for (case, after) in [
        ("the same library pattern with other pixels", with(other_pixels, library.texture.pattern_id.clone())),
        ("a generated pattern", with(Pattern::default(), None)),
        ("the same pixels, from no library pattern", with(library.texture.pattern.clone(), None)),
    ] {
        *app.session.tools.brush = library.clone();
        crate::brush_panel::commit(&mut app, &library, &after);
        assert_eq!(app.session.tools.brush.texture, after.texture, "{case}");
    }
}

/// The library holds a saved pattern larger than 128 px as a preview.
#[test]
fn a_saved_pattern_picked_on_the_page_has_the_pixels_a_reset_gives_it() {
    use photocraft_engine::preset_store::{MemBackend, open};
    let backend = MemBackend::default();
    let session = || {
        let mut s = photocraft_engine::Session::new();
        assert!(s.attach_preset_store(open(Box::new(backend.clone()))).is_empty());
        s
    };
    let mut earlier = session();
    earlier.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    earlier.execute("edit.definePattern", json!({"name": "Large"})).unwrap();
    let app = PhotocraftApp::new(session(), crate::Services::default());
    let at = app.session.patterns.items.iter().position(|p| p.name == "Large").unwrap();
    assert!(app.session.patterns.items[at].width <= 128, "a preview");

    let mut h = texture_page(app, BrushSettings::default());
    let swatch = h.query_all_by_label("Patterns").find(|n| n.accesskit_node().role() != Role::Label).unwrap().rect().center();
    click(&mut h, swatch);
    let tile = h.query_all_by_label_contains("Large").map(|n| n.rect()).next().expect("the open picker shows the pattern").center();
    click(&mut h, tile);
    let picked = h.state().1.texture.clone();

    let app = &mut h.state_mut().0;
    let large = app.session.patterns.items.remove(at);
    assert_eq!(picked.pattern_id.as_ref(), Some(&large.id));
    app.session.patterns.items.insert(0, large);
    crate::tool_memory::select(app, Tool::Brush);
    crate::paint_mouse::sync_tool_brush(app);
    let reset = reset(app).texture;
    assert!(matches!(&reset.pattern, Pattern::Tile(tile) if tile.width == 256), "made of the full 300 px");
    assert_eq!(picked.pattern, reset.pattern);
}

/// A click at `at`, then the frames that take it.
fn click(h: &mut Harness<'_, (Box<PhotocraftApp>, BrushSettings)>, at: egui::Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

#[test]
fn a_remembered_library_pattern_that_is_not_loaded_yet_comes_back_when_it_is() {
    let mut app = app(Tool::Brush);
    put_a_large_pattern_first(&mut app);
    let b = reset(&mut app);
    let saved = remembered_settings(&b).unwrap();
    let held = app.session.patterns.items.remove(0);
    let waiting = restored_settings(&app.session, &saved).unwrap();
    assert!(waiting.texture.pattern.is_placeholder() && waiting.texture.pattern_id.as_deref() == Some(held.id.as_str()));
    app.session.patterns.items.insert(0, held);
    let mut resized = waiting.clone();
    let Pattern::Procedural { size, .. } = &mut resized.texture.pattern else { panic!("the placeholder is a generated pattern") };
    *size = 300;
    for mut loaded in [waiting, resized] {
        app.session.load_brush_tips(&mut loaded).unwrap();
        assert_eq!(loaded, b);
    }
}

/// Earlier builds kept the id of a library pattern when a generated one was chosen after it, and saved the two together.
#[test]
fn a_generated_pattern_saved_with_the_id_of_an_earlier_one_stays() {
    let mut app = app(Tool::Brush);
    let store = photocraft_engine::preset_store::MemBackend::default();
    assert!(app.session.attach_preset_store(photocraft_engine::preset_store::open(Box::new(store))).is_empty());
    let mut b = reset(&mut app);
    b.texture.enabled = true;
    for in_the_library in [true, false] {
        if !in_the_library {
            app.session.patterns.items.remove(0);
        }
        for style in [PatternStyle::Paper, PatternStyle::Canvas] {
            b.texture.pattern = Pattern::Procedural { style, size: 128, seed: 1 };
            let saved = json!(b);
            assert_eq!(saved["texture"]["patternId"], json!(b.texture.pattern_id));
            let restored = restored_settings(&app.session, &saved).unwrap();
            app.run("brush.presets.save", json!({"name": "Earlier", "brush": saved})).unwrap();
            let stroke = resolve_brush(&app.session, &json!({"preset": "Earlier"}), "paint.brush").unwrap();
            app.run("tools.setBrush", json!({"preset": "Earlier"})).unwrap();
            for brush in [&restored, &stroke, &*app.session.tools.brush] {
                assert_eq!(brush.texture, Texture { pattern_id: None, ..b.texture.clone() }, "{style:?}, in the library: {in_the_library}");
            }
        }
    }
}

/// The pattern was deleted from the library before the next start: the texture is off instead of painting another pattern.
#[test]
fn a_texture_whose_library_pattern_is_gone_comes_back_turned_off() {
    let mut app = app(Tool::Brush);
    put_a_large_pattern_first(&mut app);
    let mut b = reset(&mut app);
    b.texture.enabled = true;
    let saved = remembered_settings(&b).unwrap();
    app.session.patterns.items.remove(0);
    assert!(restored_settings(&app.session, &saved).unwrap().texture.enabled, "the saved patterns may still be loading");
    let store = photocraft_engine::preset_store::MemBackend::default();
    assert!(app.session.attach_preset_store(photocraft_engine::preset_store::open(Box::new(store))).is_empty());
    let gone = restored_settings(&app.session, &saved).unwrap();
    assert!(!gone.texture.enabled);
    assert_eq!(gone.texture.pattern_id, b.texture.pattern_id);
}

/// The library may hold another pattern, or none, by the time a recorded stroke is painted.
#[test]
fn a_recorded_history_brush_stroke_carries_a_large_library_pattern_itself() {
    let mut app = app(Tool::Brush);
    put_a_large_pattern_first(&mut app);
    let mut b = reset(&mut app);
    b.texture.enabled = true;
    crate::tool_memory::select(&mut app, Tool::HistoryBrush);
    crate::paint_mouse::sync_tool_brush(&mut app);
    *app.session.tools.brush = b.clone();
    let params = crate::retouch_ui::history_brush_params(&app);
    let recorded: BrushSettings = serde_json::from_value(params["brush"].clone()).unwrap();
    assert_eq!(recorded.texture, b.texture);
}

/// While the library can't give a pattern, a stroke paints the generated one in its place. So does its recorded step, also
/// after the pattern is there.
#[test]
fn a_recorded_stroke_keeps_the_stand_in_of_a_missing_pattern() {
    let mut app = app(Tool::Brush);
    let mut b = reset(&mut app);
    b.texture.enabled = true;
    assert!(b.texture.pattern_id.is_some());
    let pattern = std::mem::replace(&mut b.texture.pattern, Pattern::placeholder());
    crate::tool_memory::select(&mut app, Tool::HistoryBrush);
    crate::paint_mouse::sync_tool_brush(&mut app);
    *app.session.tools.brush = b.clone();

    // As the step is painted again, over a brush that still has the id.
    let params = crate::retouch_ui::history_brush_params(&app);
    let mut recorded = merge_brush(&app.session.tools.brush, &params["brush"], "paint.historyBrush").unwrap();
    app.session.load_brush_tips(&mut recorded).unwrap();
    assert!(recorded.texture.enabled);
    assert_eq!(recorded.texture.pattern, b.texture.pattern);

    app.session.load_brush_tips(&mut b).unwrap();
    assert_eq!(b.texture.pattern, pattern, "the brush itself gets the library's pattern");
}

/// A saved pattern whose file can't be read is not in the library either, but it isn't deleted: the texture stays on.
#[test]
fn a_texture_whose_pattern_file_cannot_be_read_stays_on() {
    use photocraft_engine::preset_store::{MemBackend, open};
    let store = MemBackend::default();
    let mut session = photocraft_engine::Session::new();
    assert!(session.attach_preset_store(open(Box::new(store.clone()))).is_empty());
    session.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    session.execute("edit.definePattern", json!({"name": "Mine"})).unwrap();
    let at = session.patterns.items.iter().position(|p| p.name == "Mine").unwrap();
    let mine = session.patterns.items.remove(at);
    session.patterns.items.insert(0, mine);
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    crate::tool_memory::select(&mut app, Tool::Brush);
    crate::paint_mouse::sync_tool_brush(&mut app);
    let mut b = reset(&mut app);
    b.texture.enabled = true;
    let saved = remembered_settings(&b).unwrap();

    for (name, bytes) in store.files.lock().unwrap().iter_mut() {
        if name.starts_with("pattern-") {
            *bytes = b"broken".to_vec();
        }
    }
    let mut next = photocraft_engine::Session::new();
    assert_eq!(next.attach_preset_store(open(Box::new(store))).len(), 1, "one file is skipped");
    let back = restored_settings(&next, &saved).unwrap().texture;
    assert!(back.enabled);
    assert_eq!(back.pattern_id, b.texture.pattern_id);
}
