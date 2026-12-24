//! #27457: Reset All Locked Settings opens every lock and puts each section that was locked back to the current preset's
//! state; Smoothing, the other sections and the tip stay.

use photocraft_engine::paint::{BrushPreset, Control, GrayTile, Pattern, brush::PresetCaptures, brush::SectionLocks};
use serde_json::json;

use super::*;

/// A document, two presets of the user's (`Plain` with every section off, `Shaped` with a few on) and `Shaped` picked.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let preset = |name: &str, brush: BrushSettings| BrushPreset {
        name: name.into(),
        brush,
        builtin: false,
        group: "Kit".into(),
        folder: Vec::new(),
        captures: Default::default(),
    };
    let mut shaped = BrushSettings::default();
    shaped.shape_dynamics.enabled = true;
    shaped.shape_dynamics.size.jitter = 0.35;
    shaped.shape_dynamics.angle.control = Control::Direction;
    shaped.noise = true;
    *app.session.tools.presets = std::sync::Arc::new(vec![preset("Plain", BrushSettings::default()), preset("Shaped", shaped)]);
    pick(&mut app, "Shaped");
    app
}

fn pick(app: &mut PhotocraftApp, name: &str) {
    app.run("tools.setBrush", json!({"preset": name})).unwrap();
}

fn set(app: &mut PhotocraftApp, edit: impl FnOnce(&mut BrushSettings)) {
    let before = (*app.session.tools.brush).clone();
    let mut after = before.clone();
    edit(&mut after);
    commit(app, &before, &after);
    assert_eq!(*app.session.tools.brush, after, "the edit is in the brush");
}

fn reset_locks(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    assert!(run_fired(app, &ctx, &CommandRef::from(BrushSettingsCommand::ResetLocks)));
}

#[test]
fn a_locked_section_goes_back_to_a_preset_that_has_it_off() {
    let mut app = app();
    set(&mut app, |b| {
        b.shape_dynamics.size.jitter = 1.0;
        b.shape_dynamics.angle.jitter = 1.0;
        b.locks.shape_dynamics = true;
    });
    pick(&mut app, "Plain");
    assert_eq!(app.session.tools.brush.shape_dynamics.size.jitter, 1.0, "the lock carried the section over");

    reset_locks(&mut app);
    let brush = &app.session.tools.brush;
    assert_eq!(brush.locks, SectionLocks::default());
    assert_eq!(brush.shape_dynamics, BrushSettings::default().shape_dynamics, "Plain has the section off at 0 %");
    assert_eq!(app.session.tools.current_preset.as_deref(), Some("Plain"), "the preset stays current");
}

#[test]
fn a_locked_section_goes_back_to_a_preset_that_has_it_on() {
    let mut app = app();
    set(&mut app, |b| {
        b.shape_dynamics.enabled = false;
        b.shape_dynamics.size.jitter = 0.9;
        b.shape_dynamics.angle.control = Control::Off;
        b.noise = false;
        b.locks.shape_dynamics = true;
        b.locks.noise = true;
    });
    reset_locks(&mut app);
    let brush = &app.session.tools.brush;
    assert!(brush.shape_dynamics.enabled && brush.noise, "Shaped has both sections on");
    assert_eq!(brush.shape_dynamics.size.jitter, 0.35);
    assert_eq!(brush.shape_dynamics.angle.control, Control::Direction);
}

#[test]
fn every_section_that_can_be_locked_goes_back_to_the_preset() {
    for (section, (name, _)) in SECTIONS.iter().enumerate().skip(1).filter(|(_, (name, _))| *name != "Smoothing") {
        let mut app = app();
        pick(&mut app, "Plain");
        let preset = (*app.session.tools.brush).clone();
        set(&mut app, |b| {
            let on = section_flag(b, section).expect("a section with a check box");
            *on = !*on;
            *section_lock(b, section).expect("a section with a lock") = true;
        });
        reset_locks(&mut app);
        let mut expected = preset;
        let mut brush = (*app.session.tools.brush).clone();
        assert_eq!(section_flag(&mut brush, section), section_flag(&mut expected, section), "{}", name);
        assert_eq!(brush.locks, SectionLocks::default(), "{}", name);
    }
}

/// Picking a preset never changes the tool's Smoothing, so the reset leaves it alone, too.
#[test]
fn a_locked_smoothing_keeps_its_settings_and_only_its_lock_opens() {
    let mut app = app();
    set(&mut app, |b| {
        b.smoothing.amount = 0.5;
        b.smoothing.pulled_string = true;
        b.locks.smoothing = true;
    });
    let mut expected = (*app.session.tools.brush).clone();
    reset_locks(&mut app);
    expected.locks = SectionLocks::default();
    assert_eq!(*app.session.tools.brush, expected);
}

#[test]
fn sections_without_a_lock_and_the_tip_keep_their_changes() {
    let mut app = app();
    set(&mut app, |b| {
        b.size = 77.0;
        b.angle = 30.0;
        b.scattering.enabled = true;
        b.scattering.scatter.jitter = 0.6;
        b.transfer.enabled = true;
        b.transfer.opacity.jitter = 0.4;
        b.noise = false;
        b.locks.noise = true;
    });
    let mut expected = (*app.session.tools.brush).clone();
    reset_locks(&mut app);
    expected.noise = true;
    expected.locks = SectionLocks::default();
    assert_eq!(*app.session.tools.brush, expected, "only the locked Noise and the locks change");
}

#[test]
fn without_a_current_preset_the_locks_open_and_the_sections_stay() {
    let mut app = app();
    set(&mut app, |b| {
        b.shape_dynamics.size.jitter = 0.9;
        b.locks.shape_dynamics = true;
    });
    app.session.tools.current_preset = None;
    let mut expected = (*app.session.tools.brush).clone();
    reset_locks(&mut app);
    expected.locks = SectionLocks::default();
    assert_eq!(*app.session.tools.brush, expected);
}

#[test]
fn a_locked_texture_with_a_library_pattern_goes_back_to_the_generated_pattern() {
    let mut app = app();
    let id = app.session.patterns.items.first().expect("a built-in pattern").id.clone();
    set(&mut app, |b| {
        b.texture.pattern = Pattern::Tile(GrayTile::from_fn(8, 8, |x, y| ((x + y) % 2) as f32));
        b.texture.pattern_id = Some(id.clone());
        b.locks.texture = true;
    });
    pick(&mut app, "Plain");
    assert_eq!(app.session.tools.brush.texture.pattern_id, Some(id), "the lock carried the pattern over");
    reset_locks(&mut app);
    let texture = &app.session.tools.brush.texture;
    assert_eq!(texture.pattern_id, None, "the picker shows no library pattern as selected");
    assert_eq!(*texture, BrushSettings::default().texture);
}

#[test]
fn a_locked_texture_that_differs_only_in_its_library_pattern_loses_that_pattern() {
    let mut app = app();
    let tile = Pattern::Tile(GrayTile::from_fn(8, 8, |x, y| ((x + y) % 2) as f32));
    let id = app.session.patterns.items.first().expect("a built-in pattern").id.clone();
    std::sync::Arc::make_mut(&mut *app.session.tools.presets)[1].brush.texture.pattern = tile.clone();
    set(&mut app, |b| {
        b.texture.pattern = tile.clone();
        b.texture.pattern_id = Some(id);
        b.locks.texture = true;
    });
    reset_locks(&mut app);
    let texture = &app.session.tools.brush.texture;
    assert_eq!(texture.pattern_id, None);
    assert_eq!(*texture, app.session.tools.presets[1].brush.texture);
}

/// The Dual Brush tip keeps its size relative to the brush, as when the preset is picked or the brush resized.
#[test]
fn a_locked_dual_brush_goes_back_to_the_preset_in_proportion_to_the_brush() {
    for captures_size in [true, false] {
        let mut app = app();
        let mut brush = BrushSettings { size: 100.0, ..Default::default() };
        brush.dual_brush.enabled = true;
        brush.dual_brush.size = 50.0;
        let captures = PresetCaptures { size: captures_size, ..Default::default() };
        let half = BrushPreset { name: "Half".into(), brush, builtin: false, group: "Kit".into(), folder: Vec::new(), captures };
        std::sync::Arc::make_mut(&mut *app.session.tools.presets).push(half);
        pick(&mut app, "Half");
        app.run("tools.setBrush", json!({"size": 20.0})).unwrap();
        let dual = |app: &PhotocraftApp| app.session.tools.brush.dual_brush.size;
        assert!((dual(&app) - 10.0).abs() < 1e-3, "half the brush, as in the preset: {}", dual(&app));
        set(&mut app, |b| {
            b.dual_brush.size = 33.0;
            b.locks.dual_brush = true;
        });
        reset_locks(&mut app);
        assert!((dual(&app) - 10.0).abs() < 1e-3, "captures its size: {captures_size}, {}", dual(&app));
        assert_eq!(app.session.tools.brush.size, 20.0, "the brush keeps its size");
    }
}

/// The current preset is another `Shaped`, in a group that is not listed yet: the one that is listed only has its name.
#[test]
fn while_the_current_preset_is_still_loading_the_locks_open_and_the_sections_stay() {
    let mut app = app();
    set(&mut app, |b| {
        b.shape_dynamics.size.jitter = 0.9;
        b.locks.shape_dynamics = true;
    });
    app.session.tools.pending_preset_entry = Some((Some("Later".into()), 0));
    let mut expected = (*app.session.tools.brush).clone();
    reset_locks(&mut app);
    expected.locks = SectionLocks::default();
    assert_eq!(*app.session.tools.brush, expected);
}

#[test]
fn a_shared_preset_name_resets_to_the_one_that_was_picked() {
    let mut app = app();
    let mut twin = app.session.tools.presets[1].clone();
    twin.brush.shape_dynamics.size.jitter = 0.8;
    std::sync::Arc::make_mut(&mut *app.session.tools.presets).push(twin);
    app.session.tools.current_preset_occurrence = 1;
    let mut brush = (*app.session.tools.brush).clone();
    brush.shape_dynamics.size.jitter = 0.1;
    brush.locks.shape_dynamics = true;
    *app.session.tools.brush = brush;
    reset_locks(&mut app);
    assert_eq!(app.session.tools.brush.shape_dynamics.size.jitter, 0.8, "the second Shaped is the current preset");
}

#[test]
fn the_reset_adds_no_history_state() {
    let mut app = app();
    set(&mut app, |b| {
        b.shape_dynamics.size.jitter = 0.9;
        b.locks.shape_dynamics = true;
    });
    let steps = app.session.active().unwrap().history.past_len();
    reset_locks(&mut app);
    assert_eq!(app.session.tools.brush.shape_dynamics.size.jitter, 0.35);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
}
