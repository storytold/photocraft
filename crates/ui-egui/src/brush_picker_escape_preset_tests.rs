//! #25070: Escape in the Brush Preset picker puts back a preset clicked while it was open, with its size and hardness,
//! as it does the typed and dragged values; Enter keeps the click. The revert is a tool setting: no history step.

use crate::app::framework::BuildApp as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::presets::{PresetsExt, tools::ToolPreset};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The canvas picker open on a 13 px, 0 % hardness Soft Round brush.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("tools.setBrush", json!({"preset": "Soft Round"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 13, "hardness": 0.0}})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    // The tests click presets of the built-in groups, which start closed (#27093).
    app.ui.brush_picker_state.browser.toggled.clear();
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            // The canvas shows the picker itself (`canvas_tool_menu::run`).
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(3);
    h
}

/// Size, hardness and the current preset of the brush tool.
fn brush(h: &Harness<'static, Box<PhotocraftApp>>) -> (f32, f32, Option<String>) {
    let tools = &h.state().session.tools;
    (tools.brush.size, tools.brush.hardness, tools.current_preset.clone())
}

/// Scrolls the open picker's list up until `label` is shown: the picker opens scrolled to its current preset.
fn scroll_to(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    for _ in 0..30 {
        if h.query_by_label(label).is_some() {
            return;
        }
        let over = h.query_all_by_label("Brush Preset picker").last().expect("the picker's list").rect().center();
        h.hover_at(over);
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, 200.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.run_steps(2);
    }
    panic!("{label} never scrolled into view");
}

const OPENED: (f32, f32) = (13.0, 0.0);

#[test]
fn escape_puts_back_a_clicked_preset_and_its_brush() {
    let mut h = harness();
    let steps = h.state().session.active().unwrap().history.past_len();
    assert_eq!(brush(&h).2.as_deref(), Some("Soft Round"));
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    assert_eq!(brush(&h).2.as_deref(), Some("Hard Round"), "the click picks the preset");
    assert_eq!(brush(&h).1, 1.0, "and brings its hardness");
    assert!(h.state().ui.brush_picker.is_some(), "the picker stays open");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.brush_picker, None, "Escape closes the picker");
    let (size, hardness, preset) = brush(&h);
    assert_eq!((size, hardness), OPENED, "the brush is back");
    assert_eq!(preset.as_deref(), Some("Soft Round"), "and so is its preset");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "no history step");
}

/// #25428: the pick clears the Tool Presets highlight; Escape, which puts the brush back, puts the highlight back too.
#[test]
fn escape_after_a_pick_puts_back_the_tool_presets_highlight() {
    let mut h = harness();
    // A saved preset: a highlight that names no row is dropped (#28405).
    h.state_mut().session.presets_mut().tool_presets.push(ToolPreset { name: "Applied".into(), tool: "brush".into(), options: json!({}) });
    h.state_mut().ui.presets_ui.selected.insert("toolPresets".into(), "Applied".into());
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    assert!(!h.state().ui.presets_ui.selected.contains_key("toolPresets"), "the pick clears the highlight");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Applied"));
}

/// #28405: the highlight goes back to the row it was on, also when an earlier row of its name went meanwhile.
#[test]
fn escape_after_a_pick_highlights_the_same_one_of_two_tool_presets_sharing_a_name() {
    let mut h = harness();
    let ink = |size: f64| ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"brush": {"size": size}}) };
    h.state_mut().session.presets_mut().tool_presets = vec![ink(20.0), ink(80.0), ink(90.0)];
    crate::preset_panels::tool_presets::remember_selection(h.state_mut(), &crate::preset_panels::tool_presets::row_key("Ink", 1));
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    h.state_mut().run("tool.presets.edit", json!({"action": "delete", "preset": "Ink", "occurrence": 0})).unwrap();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.presets_ui.selected.get("toolPresets"), Some(&crate::preset_panels::tool_presets::row_key("Ink", 0)));
}

#[test]
fn escape_without_a_pick_keeps_the_brush_the_picker_opened_with() {
    let mut h = harness();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let (size, hardness, preset) = brush(&h);
    assert_eq!((size, hardness), OPENED);
    assert_eq!(preset.as_deref(), Some("Soft Round"));
}

#[test]
fn enter_keeps_a_clicked_preset() {
    let mut h = harness();
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().ui.brush_picker, None, "Enter closes the picker");
    assert_eq!(brush(&h).2.as_deref(), Some("Hard Round"), "and keeps the preset");
    assert_eq!(brush(&h).1, 1.0);
}

#[test]
fn escape_after_a_pick_keeps_the_foreground_an_include_color_preset_left() {
    let mut h = harness();
    // The picker opened on a preset saved with Include Color (red); the foreground was changed to blue after picking it.
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let blue = [0.0, 0.0, 1.0, 1.0];
    {
        let app = h.state_mut();
        app.run("tools.setColors", json!({"foreground": [1.0, 0.0, 0.0, 1.0]})).unwrap();
        app.run("brush.presets.save", json!({"name": "Red Round", "color": true})).unwrap();
        app.run("tools.setBrush", json!({"preset": "Red Round"})).unwrap();
        app.run("tools.setColors", json!({"foreground": blue})).unwrap();
        app.sync_views();
    }
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(3);
    scroll_to(&mut h, "Hard Round, 30 px");
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(brush(&h).2.as_deref(), Some("Red Round"), "the preset is back");
    assert_eq!(h.state().session.tools.foreground, blue, "without bringing its colour over the foreground");
}

/// #28241: a pick of a preset made with the Eraser changes its mode, and Escape puts the mode back with the brush.
#[test]
fn escape_after_a_pick_puts_the_eraser_mode_back() {
    let mut h = harness();
    reopen_after(&mut h, |app| {
        app.ui.tool = Tool::Eraser;
        app.run("brush.presets.save", json!({"name": "Hard Round", "eraserMode": "pencil"})).unwrap();
        app.run("tools.setBrush", json!({"preset": "Soft Round"})).unwrap();
        app.ui.tool_options.eraser_mode = "brush".into();
    });
    scroll_to(&mut h, "Hard Round, 13 px");
    h.get_by_label("Hard Round, 13 px").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.eraser_mode, "pencil", "the click picks the preset and its mode");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.eraser_mode, "brush");
}

/// A preset can be current with only its main tip loadable, so putting it back fails: the Eraser's mode still returns.
#[test]
fn escape_puts_the_eraser_mode_back_when_the_former_preset_cannot_load() {
    use photocraft_engine::paint::{GrayTile, StoredTile, TipShape};

    let mut h = harness();
    reopen_after(&mut h, |app| {
        app.ui.tool = Tool::Eraser;
        app.run("brush.presets.save", json!({"name": "Hard Round", "eraserMode": "pencil"})).unwrap();
        add_presets(app, "Lost", &[false]);
        let lost = std::sync::Arc::make_mut(&mut *app.session.tools.presets).iter_mut().find(|p| p.name == "Lost").unwrap();
        lost.brush.dual_brush.tip =
            TipShape::Stored(StoredTile { key: "gone".into(), width: 1, height: 1, preview: GrayTile::from_fn(1, 1, |_, _| 1.0).into(), full: None });
        app.run("brush.presets.setCurrent", json!({"name": "Lost"})).unwrap();
        app.ui.tool_options.eraser_mode = "brush".into();
    });
    scroll_to(&mut h, "Hard Round, 13 px");
    h.get_by_label("Hard Round, 13 px").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.eraser_mode, "pencil", "the click picks the preset and its mode");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.state().ui.status.contains("gone"), "{}", h.state().ui.status);
    assert_eq!(h.state().ui.tool_options.eraser_mode, "brush");
}

/// #28230: putting a preset saved with Include Pattern back does not bring its pattern over the one chosen since.
#[test]
fn escape_after_a_pick_keeps_the_pattern_an_include_pattern_preset_left() {
    let mut h = harness();
    let [saved, own] = [1, 2].map(|i| h.state().session.patterns.items[i].id.clone());
    reopen_after(&mut h, |app| {
        app.ui.tool = Tool::PatternStamp;
        app.run("brush.presets.save", json!({"name": "Patterned", "pattern": saved})).unwrap();
        app.ui.tool_options.pattern_stamp_pattern = Some(own.clone());
    });
    scroll_to(&mut h, "Hard Round, 30 px");
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    assert_eq!(brush(&h).2.as_deref(), Some("Hard Round"));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(brush(&h).2.as_deref(), Some("Patterned"), "the preset is back");
    assert_eq!(h.state().ui.tool_options.pattern_stamp_pattern, Some(own));
}

#[test]
fn escape_after_a_pick_puts_back_a_zero_opacity() {
    let mut h = harness();
    // 0 % opacity, as the HUD drag can leave it (#17618).
    h.state_mut().run("tools.setBrush", json!({"brush": {"opacity": 0.0}, "allowZeroOpacity": true})).unwrap();
    assert_eq!(h.state().session.tools.brush.opacity, 0.0);
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    assert!(h.state().session.tools.brush.opacity > 0.0, "the preset brings its opacity");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.opacity, 0.0, "Escape puts back 0 %, not the 1 % floor of typed values");
}

/// Closes the picker, runs `setup` on the app, then opens the picker again.
fn reopen_after(h: &mut Harness<'static, Box<PhotocraftApp>>, setup: impl FnOnce(&mut PhotocraftApp)) {
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    setup(h.state_mut());
    h.state_mut().sync_views();
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(3);
}

/// Adds user presets named `name`, copies of Soft Round with `square` as given, one per entry.
fn add_presets(app: &mut PhotocraftApp, name: &str, squares: &[bool]) {
    let base = app.session.tools.presets.iter().find(|p| p.name == "Soft Round").unwrap().clone();
    let presets = std::sync::Arc::make_mut(&mut *app.session.tools.presets);
    for &square in squares {
        let mut p = base.clone();
        (p.name, p.builtin, p.brush.square) = (name.into(), false, square);
        presets.push(p);
    }
}

#[test]
fn escape_after_a_pick_puts_back_the_same_one_of_two_presets_sharing_a_name() {
    let mut h = harness();
    reopen_after(&mut h, |app| {
        add_presets(app, "Dup", &[false, false]);
        app.run("tools.setBrush", json!({"preset": "Dup"})).unwrap();
        // The second "Dup", as Define Brush Preset marks the entry it appends.
        app.session.tools.current_preset_occurrence = 1;
    });
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let tools = &h.state().session.tools;
    assert_eq!((tools.current_preset.as_deref(), tools.current_preset_occurrence), (Some("Dup"), 1), "the second Dup is current again");
}

#[test]
fn escape_after_a_pick_puts_back_a_square_tip_that_was_off() {
    let mut h = harness();
    reopen_after(&mut h, |app| {
        add_presets(app, "Block", &[true]);
        app.run("tools.setBrush", json!({"preset": "Block"})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"square": false}})).unwrap();
    });
    assert!(!h.state().session.tools.brush.square);
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(brush(&h).2.as_deref(), Some("Block"), "the preset is back");
    assert!(!h.state().session.tools.brush.square, "with the square tip off, as the brush had it");
}

#[test]
fn escape_after_a_pick_puts_back_the_dual_tip_size_with_the_size() {
    let mut h = harness();
    reopen_after(&mut h, |app| {
        let mut duo = app.session.tools.presets.iter().find(|p| p.name == "Soft Round").unwrap().clone();
        (duo.name, duo.builtin, duo.brush.size) = ("Duo".into(), false, 10.0);
        (duo.brush.dual_brush.enabled, duo.brush.dual_brush.size) = (true, 5.0);
        // Saved with its size, so putting it back brings 10 px and the restore sets the size the brush had over it.
        duo.captures.size = true;
        std::sync::Arc::make_mut(&mut *app.session.tools.presets).push(duo);
        app.run("tools.setBrush", json!({"preset": "Duo"})).unwrap();
        // A size other than the preset's, with the dual tip as the preset has it.
        app.run("tools.setBrush", json!({"brush": {"size": 20, "dualBrush": {"size": 5}}})).unwrap();
    });
    let opened = h.state().session.tools.brush.dual_brush.size;
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let b = &h.state().session.tools.brush;
    assert_eq!(b.size, 20.0, "the size is back");
    assert_eq!(b.dual_brush.size, opened, "and the dual tip keeps the size it had, not one scaled to the size");
}
