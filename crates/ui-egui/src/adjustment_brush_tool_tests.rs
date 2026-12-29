//! #12519: the Adjustment Brush Tool in the shell: its options bar, and strokes through the real pointer path that make an
//! adjustment layer whose mask is the stroke, or paint into it.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// A 200 x 200 document with a painted layer active and the Adjustment Brush picked, its brush
/// swapped in as a frame does.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    pick(&mut app);
    app
}

fn pick(app: &mut PhotocraftApp) {
    app.ui.tool = Tool::AdjustmentBrush;
    crate::paint_mouse::sync_tool_brush(app);
    app.sync_views();
}

fn stroke(app: &mut PhotocraftApp, y: f64) {
    tool_event(app, ToolEvent::Down { x: 40.0, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: 160.0, y, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 160.0, y }, Modifiers::NONE);
    app.sync_views();
}

fn active(app: &PhotocraftApp) -> &photocraft_doc::Layer {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.walk().len()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn mask_at(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    active(app).mask.as_ref().expect("a mask").surface.sample_channel(x, y, 0)
}

const SUBTRACT: &str = "Subtract from mask areas to remove adjustment from areas of the image";
const ADD: &str = "Add to mask areas to apply adjustment to more of the image";

/// Whether the options bar picks the control named `label`.
fn lit(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

/// The messages of the open framework alerts.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

fn bar(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 200.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The centre x of the control named `label` (not a caption's text node).
fn x_of(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> f32 {
    let named = h.query_all_by_label(label).find(|n| n.accesskit_node().role() != Role::Label);
    let all = || h.query_all_by_role(Role::Button).filter_map(|n| n.accesskit_node().label()).collect::<Vec<_>>();
    named.unwrap_or_else(|| panic!("no {label:?} in {:?}", all())).rect().center().x
}

#[test]
fn the_options_bar_shows_its_controls_in_order() {
    let h = bar(app());
    let xs = [
        x_of(&h, "Adjustment:"),
        x_of(&h, "Subtract from mask areas to remove adjustment from areas of the image"),
        x_of(&h, "Add to mask areas to apply adjustment to more of the image"),
        x_of(&h, "Always use pressure for size"),
        x_of(&h, "Choose an object and have the adjustment applied to it"),
        x_of(&h, "Overlay"),
        x_of(&h, "Opacity:"),
        x_of(&h, "Always use pressure for opacity"),
        x_of(&h, "Flow:"),
        x_of(&h, "Enable airbrush-style build-up effects"),
    ];
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right: {xs:?}");
}

#[test]
fn subtract_and_add_swap_the_colours_and_the_paint() {
    let mut app = app();
    stroke(&mut app, 100.0);
    let mut h = bar(app);
    h.get_by_label("Subtract from mask areas to remove adjustment from areas of the image").click();
    h.run_steps(2);
    let app = h.state();
    assert!(app.ui.tool_options.adjustment_brush_subtract);
    assert_eq!((app.session.tools.foreground, app.session.tools.background), ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]));
    h.get_by_label("Add to mask areas to apply adjustment to more of the image").click();
    h.run_steps(2);
    let app = h.state();
    assert!(!app.ui.tool_options.adjustment_brush_subtract);
    assert_eq!((app.session.tools.foreground, app.session.tools.background), ([1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]));
}

/// Subtract acts on an existing adjustment layer only: with a pixel layer active the click leaves Add on, and the
/// first stroke shows the adjustment. Subtract left on from another layer's mask doesn't carry over either.
#[test]
fn a_stroke_that_makes_a_layer_adds_whatever_the_mask_mode_was() {
    let app = app();
    let pixels = active(&app).id.0;
    let swatches = (app.session.tools.foreground, app.session.tools.background);
    let mut h = bar(app);
    h.get_by_label(SUBTRACT).click();
    h.run_steps(2);
    let app = h.state_mut();
    assert!(!app.ui.tool_options.adjustment_brush_subtract, "Add stays on");
    assert_eq!((app.session.tools.foreground, app.session.tools.background), swatches);
    stroke(app, 100.0);
    assert!(mask_at(app, 100, 100) > 0.98 && mask_at(app, 100, 10) == 0.0);
    assert_eq!((app.session.tools.foreground, app.session.tools.background), ([1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]));

    h.run_steps(2);
    h.get_by_label(SUBTRACT).click();
    h.run_steps(2);
    let app = h.state_mut();
    stroke(app, 100.0);
    assert!(mask_at(app, 100, 100) < 0.02, "Subtract paints the existing mask black");
    app.run("layer.select", json!({"layer": pixels})).unwrap();
    app.sync_views();
    let n = layers(app);
    stroke(app, 100.0);
    assert_eq!(layers(app), n + 1, "{}", app.ui.status);
    assert!(mask_at(app, 100, 100) > 0.98, "the next new layer is painted white");
    assert!(!app.ui.tool_options.adjustment_brush_subtract);
}

#[test]
fn the_first_stroke_makes_the_layer_in_one_history_state() {
    let mut app = app();
    let (n, past) = (layers(&app), steps(&app));
    stroke(&mut app, 100.0);
    assert_eq!((layers(&app), steps(&app)), (n + 1, past + 1), "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("New Adjustment Layer"));
    assert_eq!(active(&app).name, "Light 1", "the tool starts on Light");
    assert!(matches!(active(&app).content, LayerContent::Adjustment(Adjustment::Light { .. })));
    assert!(mask_at(&app, 100, 100) > 0.98 && mask_at(&app, 100, 10) == 0.0);
    assert!(app.ui.mask_target, "the new mask is targeted");
    // A second stroke paints the same mask.
    stroke(&mut app, 30.0);
    assert_eq!((layers(&app), steps(&app)), (n + 1, past + 2));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Adjustment Brush"));
    assert!(mask_at(&app, 100, 30) > 0.98);
}

#[test]
fn a_hidden_locked_or_group_layer_does_not_refuse_the_stroke() {
    // One app: the stroke and the setup are undone for the next one.
    let mut app = app();
    let (id, past) = (active(&app).id.0, steps(&app));
    for setup in ["hidden", "locked", "group", "type"] {
        match setup {
            "hidden" => app.run("layer.setProps", json!({"layer": id, "visible": false})).map(|_| ()),
            "locked" => app.run("layer.lockLayers", json!({"all": true})).map(|_| ()),
            "group" => app.run("layer.new.group", json!({})).map(|_| ()),
            _ => app.run("type.create", json!({"text": "Hi", "x": 20, "y": 40})).map(|_| ()),
        }
        .unwrap_or_else(|e| panic!("{setup}: {e}"));
        pick(&mut app);
        let n = layers(&app);
        stroke(&mut app, 100.0);
        assert!(app.framework.dialogs.open_dialogs().is_empty(), "{setup}: {:?}", alerts(&app));
        assert_eq!(layers(&app), n + 1, "{setup}: {}", app.ui.status);
        assert!(matches!(active(&app).content, LayerContent::Adjustment(_)), "{setup}");
        while steps(&app) > past {
            app.run("edit.undo", json!({})).unwrap();
        }
        assert_eq!(active(&app).id.0, id, "{setup}: undone");
    }
}

/// #31672: with a hidden adjustment layer of the dropdown's kind active the press is refused with an alert, by a stroke
/// and by "Choose an object", and its mask and the history stay.
#[test]
fn a_hidden_adjustment_layer_of_the_same_kind_refuses_the_press() {
    let mut app = app();
    stroke(&mut app, 100.0);
    let id = active(&app).id.0;
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    let before = (layers(&app), steps(&app), mask_at(&app, 100, 30));
    for choose in [false, true] {
        app.ui.tool_options.adjustment_brush_choose_object = choose;
        stroke(&mut app, 30.0);
        assert_eq!(alerts(&app), ["Could not use the adjustment brush because the target layer is hidden."], "choose {choose}");
        assert_eq!((layers(&app), steps(&app), mask_at(&app, 100, 30)), before, "choose {choose}");
        let alert = app.framework.dialogs.open_dialogs().first().map(|d| d.id).unwrap();
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, alert).unwrap();
    }
    // The ⌥-click of "Choose an object" only samples a colour.
    tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 30.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 30.0 }, Modifiers::ALT);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before.1);

    app.ui.tool_options.adjustment_brush_choose_object = false;
    app.run("layer.setProps", json!({"layer": id, "visible": true})).unwrap();
    crate::adjustment_brush::set_subtract(&mut app, false);
    stroke(&mut app, 30.0);
    assert!(mask_at(&app, 100, 30) > 0.98, "shown again, it paints");
}

#[test]
fn selecting_an_adjustment_layer_sets_the_dropdown() {
    let mut app = app();
    app.run("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    crate::adjustment_brush::follow_active_layer(&mut app);
    assert_eq!(crate::adjustment_brush::kind(&app), "curves");
    // A pick after that sticks while the layer stays active.
    app.ui.tool_options.adjustment_brush_kind = "exposure".into();
    crate::adjustment_brush::follow_active_layer(&mut app);
    assert_eq!(crate::adjustment_brush::kind(&app), "exposure");
    // And a stroke with it makes an Exposure layer above the Curves one.
    let n = layers(&app);
    stroke(&mut app, 100.0);
    assert_eq!((layers(&app), active(&app).name.as_str()), (n + 1, "Exposure 1"));
    // The brush paints Grain (#25442), so a Grain layer sets it too.
    app.run("layer.newAdjustmentLayer.grain", json!({"amount": 40})).unwrap();
    crate::adjustment_brush::follow_active_layer(&mut app);
    assert_eq!(crate::adjustment_brush::kind(&app), "grain");
}

/// A Brightness/Contrast layer counts as Light (#25441): the click paints its mask, in 8 bit RGB too, where
/// a new layer is a Light layer. Off that layer the dropdown keeps Light.
#[test]
fn a_brightness_contrast_layer_sets_the_dropdown_to_light() {
    let mut app = app();
    let pixels = active(&app).id.0;
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({"brightness": 20, "contrast": 10})).unwrap();
    app.ui.tool_options.adjustment_brush_kind = "curves".into();
    crate::adjustment_brush::set_subtract(&mut app, true);
    let (n, id, before) = (layers(&app), active(&app).id, active(&app).content.clone());
    stroke(&mut app, 100.0);
    assert_eq!(crate::adjustment_brush::kind(&app), "light");
    assert_eq!((layers(&app), active(&app).id), (n, id), "{}", app.ui.status);
    assert!(active(&app).content == before, "its values stay");
    assert!(mask_at(&app, 100, 100) < 0.02 && mask_at(&app, 100, 10) == 1.0, "Subtract painted its mask");

    app.run("layer.select", json!({"layer": pixels})).unwrap();
    crate::adjustment_brush::follow_active_layer(&mut app);
    assert_eq!(crate::adjustment_brush::kind(&app), "light");
    stroke(&mut app, 100.0);
    assert!(matches!(active(&app).content, LayerContent::Adjustment(Adjustment::Light { .. })), "{}", app.ui.status);
}

/// A Brightness/Contrast layer counts as Light, so without a mask the dropdown follows to it and the stroke changes
/// nothing and says why (#31669).
#[test]
fn a_maskless_brightness_contrast_layer_sets_light_and_refuses_the_stroke() {
    let mut app = app();
    app.ui.tool_options.adjustment_brush_kind = "curves".into();
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({"brightness": 20})).unwrap();
    app.run("layer.layerMask.delete", json!({})).unwrap();
    assert!(active(&app).mask.is_none());
    let before = (layers(&app), steps(&app), active(&app).id);
    stroke(&mut app, 100.0);
    assert_eq!(crate::adjustment_brush::kind(&app), "light");
    assert_eq!((layers(&app), steps(&app), active(&app).id), before);
    assert!(app.ui.status_error && app.ui.status.contains("no layer mask"), "{}", app.ui.status);
}

/// Multichannel has no Light entry: there such a layer leaves the chosen adjustment alone.
#[test]
fn a_maskless_brightness_contrast_layer_keeps_the_choice_in_multichannel() {
    let mut app = app();
    app.ui.tool_options.adjustment_brush_kind = "curves".into();
    app.run("layer.newAdjustmentLayer.brightnessContrast", json!({"brightness": 20})).unwrap();
    app.run("layer.layerMask.delete", json!({})).unwrap();
    // New Adjustment Layer refuses this layer in Multichannel (#28272) and the conversion flattens, so the mode is set directly.
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).mode = photocraft_color::ColorMode::Multichannel;
    crate::adjustment_brush::follow_active_layer(&mut app);
    assert_eq!(crate::adjustment_brush::kind(&app), "curves");
}

/// A stroke on an adjustment layer without a mask changes nothing and says why (#31669); with another kind
/// picked it makes that layer above.
#[test]
fn a_stroke_on_a_maskless_adjustment_layer_changes_nothing_and_says_why() {
    let mut app = app();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    app.run("layer.layerMask.delete", json!({})).unwrap();
    app.sync_views();
    let before = (layers(&app), steps(&app), active(&app).id);
    stroke(&mut app, 100.0);
    assert_eq!(crate::adjustment_brush::kind(&app), "invert");
    assert_eq!((layers(&app), steps(&app), active(&app).id), before);
    assert!(app.ui.status_error && app.ui.status.contains("no layer mask"), "{}", app.ui.status);

    app.ui.tool_options.adjustment_brush_kind = "levels".into();
    stroke(&mut app, 100.0);
    assert_eq!((layers(&app), active(&app).name.as_str()), (before.0 + 1, "Levels 1"));
}

#[test]
fn greyed_entries_fall_back_to_the_first_offered_one() {
    let mut app = app();
    app.run("image.mode.bits32", json!({})).unwrap();
    app.ui.tool_options.adjustment_brush_kind = "posterize".into();
    assert_eq!(crate::adjustment_brush::kind(&app), "light");
    stroke(&mut app, 100.0);
    assert_eq!(active(&app).name, "Light 1", "{}", app.ui.status);
}

#[test]
fn indexed_color_alerts_at_the_press_and_changes_nothing() {
    let mut app = app();
    app.run("layer.flatten", json!({})).ok();
    app.run("image.mode.indexedColor", json!({})).unwrap();
    pick(&mut app);
    let (n, past) = (layers(&app), steps(&app));
    stroke(&mut app, 100.0);
    assert_eq!(alerts(&app), [photocraft_engine::adjustment_brush_cmds::INDEXED_ALERT]);
    assert_eq!((layers(&app), steps(&app)), (n, past));
}

/// On an existing adjustment layer's mask the stroke paints the foreground colour, and Subtract is a black foreground,
/// so X switches between the two (#31172).
#[test]
fn x_switches_an_existing_layers_strokes_between_add_and_subtract() {
    let mut app = app();
    stroke(&mut app, 100.0);
    assert!(mask_at(&app, 100, 100) > 0.98);
    let (n, past) = (layers(&app), steps(&app));
    app.run("tools.swapColors", json!({})).unwrap();
    let swatches = (app.session.tools.foreground, app.session.tools.background);
    let mut h = bar(app);
    assert!(lit(&h, SUBTRACT) && !lit(&h, ADD), "a black foreground is Subtract");

    stroke(h.state_mut(), 100.0);
    let app = h.state();
    assert!(mask_at(app, 100, 100) < 0.02, "the stroke painted black");
    assert_eq!((app.session.tools.foreground, app.session.tools.background), swatches, "the swatches stay");
    assert_eq!((layers(app), steps(app)), (n, past + 1), "one history state, no new layer");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Adjustment Brush"));

    h.state_mut().run("tools.swapColors", json!({})).unwrap();
    h.run_steps(2);
    assert!(lit(&h, ADD) && !lit(&h, SUBTRACT), "and back");
    stroke(h.state_mut(), 100.0);
    assert!(mask_at(h.state(), 100, 100) > 0.98, "X again adds");
}

/// A grey foreground paints a partial adjustment and stays the foreground (#31172).
#[test]
fn a_grey_foreground_paints_that_grey_into_an_existing_layers_mask() {
    let mut app = app();
    stroke(&mut app, 30.0);
    app.run("tools.setColors", json!({"foreground": "#808080"})).unwrap();
    let grey = app.session.tools.foreground;
    stroke(&mut app, 150.0);
    let painted = mask_at(&app, 100, 150);
    assert!((painted - grey[0]).abs() < 0.02, "{painted}");
    assert_eq!(app.session.tools.foreground, grey);
}

/// With a grey foreground on a mask neither Subtract nor Add is picked, and a click on either sets its colours, which
/// the next stroke paints (#31172).
#[test]
fn a_click_on_either_mask_mode_replaces_a_grey_foreground() {
    let mut app = app();
    stroke(&mut app, 30.0);
    let mut h = bar(app);
    // Add where the mask is still black, Subtract where the first stroke left it white.
    for (label, value, y) in [(ADD, 1.0, 150.0), (SUBTRACT, 0.0, 30.0)] {
        h.state_mut().run("tools.setColors", json!({"foreground": "#808080"})).unwrap();
        h.run_steps(2);
        assert!(!lit(&h, ADD) && !lit(&h, SUBTRACT), "a grey is neither");
        h.get_by_label(label).click();
        h.run_steps(2);
        assert!(lit(&h, label), "{label}");
        assert_eq!(h.state().session.tools.foreground, [value, value, value, 1.0], "{label}");
        stroke(h.state_mut(), y);
        let painted = mask_at(h.state(), 100, y as i32);
        assert!((painted - value).abs() < 0.02, "{label}: {painted}");
    }
}

/// On a mask the colours hold the mode, so Reset Tool and tool presets go by them; with a pixel layer active the tool
/// reports Add before any options bar has followed the selection.
#[test]
fn reset_tool_and_tool_presets_go_by_the_mode_the_stroke_takes() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let pixels = active(&app).id.0;
    stroke(&mut app, 100.0);
    let adjustment = active(&app).id.0;

    // Black by X, not the button: the preset still saves Subtract.
    app.run("tools.swapColors", json!({})).unwrap();
    let params = crate::panels::preset_panels::tool_presets::new_params(&app, Tool::AdjustmentBrush);
    let name = app.run("tool.presets.new", params).unwrap()["name"].as_str().unwrap().to_string();

    for reset in [crate::tool_reset::RESET, crate::tool_reset::RESET_ALL] {
        app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        crate::menus::invoke(&mut app, &ctx, reset, json!({"confirmed": true})).unwrap();
        assert!(!crate::adjustment_brush::subtracts(&app), "{reset}");
        assert_eq!(app.session.tools.foreground, [1.0, 1.0, 1.0, 1.0], "{reset}");
    }

    assert!(crate::panels::preset_panels::tool_presets::select(&mut app, &name));
    assert_eq!(app.session.tools.foreground, [0.0, 0.0, 0.0, 1.0], "the preset subtracts");
    stroke(&mut app, 100.0);
    assert!(mask_at(&app, 100, 100) < 0.02);

    crate::adjustment_brush::set_subtract(&mut app, true);
    app.run("layer.select", json!({"layer": pixels})).unwrap();
    assert!(!crate::adjustment_brush::subtracts(&app), "the next stroke makes a layer, so it adds");
    app.run("layer.select", json!({"layer": adjustment})).unwrap();
    assert!(crate::adjustment_brush::subtracts(&app));
}
