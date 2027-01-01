//! The contextual task bar after Remove Background (#19674), through the real canvas, its widgets and the commands
//! they run: shown for the layer Remove Background has just masked (also after returning to that History row), its
//! fill background button, mask brushes, Settings popover and ⋯ menu.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Fill, LayerContent, LayerId, LayerMask};
use photocraft_engine::mask_view_cmds::{self, MaskViewMode};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::color_picker_ui::{self, PickTarget};
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const FILL: &str = "Fill background with color";

/// A 200 x 160 document whose pixel layer "Photo" holds a textured disc on a noisy background (a subject Remove
/// Background finds), with the Move tool, before Remove Background.
fn photo() -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.run("layer.new.layer", json!({"name": "Photo"})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    let mut seed = 7_u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 24) as f32 * 0.1 - 0.05
    };
    let mut data = Vec::with_capacity(200 * 160 * 4);
    for y in 0..160 {
        for x in 0..200 {
            let (dx, dy) = (x as f32 + 0.5 - 100.0, y as f32 + 0.5 - 80.0);
            let n = noise();
            let rgb = if dx * dx + dy * dy <= 45.0 * 45.0 {
                let t = ((x + y) as f32 * 0.35).sin() * 0.5 + 0.5;
                [0.85 + 0.05 * t + n, 0.2 + 0.3 * t + n, 0.15 + n]
            } else {
                [0.25 + n, 0.45 + n, 0.7 + n]
            };
            data.extend(rgb.map(|v| v.clamp(0.0, 1.0)));
            data.push(1.0);
        }
    }
    app.session
        .edit("Paint", |doc, _| {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().write_region(Rect::new(0, 0, 200, 160), &data);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [100.0, 80.0];
    v.clear_pending();
    h.run_steps(4);
    (h, id)
}

/// [`photo`] after Remove Background on "Photo".
fn harness() -> (AppHarness, LayerId) {
    let (mut h, id) = photo();
    h.state_mut().run("layer.removeBackground", json!({})).unwrap();
    settle(&mut h, |h| undo_label(h).as_deref() == Some("Remove Background"));
    assert!(h.state().session.active().unwrap().doc.layer(id).unwrap().mask.is_some(), "Remove Background masks the layer");
    (h, id)
}

/// Runs frames until `done` (a job or picker finishing), for at most two seconds.
fn settle(h: &mut AppHarness, done: impl Fn(&AppHarness) -> bool) {
    for _ in 0..200 {
        if done(h) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// `ui.inspect`'s `taskBar`, through the control channel.
fn inspect_task_bar(h: &mut AppHarness) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    reply["result"]["taskBar"].clone()
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn undo_label(h: &AppHarness) -> Option<String> {
    h.state().session.active().unwrap().history.undo_label().map(str::to_owned)
}

fn mask(h: &AppHarness, id: LayerId) -> LayerMask {
    h.state().session.active().unwrap().doc.layer(id).unwrap().mask.clone().expect("the layer keeps its mask")
}

/// Whether the bar is on screen: its own first member.
fn shown(h: &AppHarness) -> bool {
    h.query_by_label(FILL).is_some()
}

fn run(h: &mut AppHarness, id: &str, params: serde_json::Value) {
    h.state_mut().run(id, params).unwrap();
    h.run_steps(4);
}

fn left(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.x
}

fn top(h: &AppHarness, label: &str) -> f32 {
    h.query_by_label(label).unwrap_or_else(|| panic!("no {label}")).rect().min.y
}

fn open_more(h: &mut AppHarness) {
    h.get_by_label("More options").click();
    h.run_steps(3);
}

fn open_settings(h: &mut AppHarness) {
    h.get_by_label("Settings").click();
    h.run_steps(3);
}

#[test]
fn translated_command_buttons_in_cutout_task_bar() {
    let Some(lang) = crate::i18n::Lang::from_code("tr") else { return };
    let (mut h, _) = harness();
    h.state_mut().run("prefs.set", json!({"path": "interface.language", "value": "tr"})).unwrap();
    h.run_steps(4);
    h.get_by_label(crate::i18n::tr(lang, "Settings")).click();
    h.run_steps(4);
    let translated = crate::i18n::tr(lang, "Select and Mask…");
    assert_ne!(translated, "Select and Mask…");
    assert!(h.query_by_role_and_label(Role::Button, "Select and Mask…").is_none());
    h.get_by_role_and_label(Role::Button, translated).click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.open_dialogs().iter().any(|d| d.key.as_deref() == Some("select.selectAndMask")));
}

/// Types `text` into the Settings popover's field named `name` and commits it with Enter.
fn type_property(h: &mut AppHarness, name: &str, text: &str) {
    h.query_all_by_label(name)
        .find(|n| matches!(n.accesskit_node().role(), Role::SpinButton | Role::TextInput))
        .unwrap_or_else(|| panic!("the {name} field"))
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

/// The open Fill Behind picker.
fn fill_picker(h: &AppHarness) -> Option<craft::ui::dialog::DialogId> {
    color_picker_ui::find(h.state(), |t| matches!(t, PickTarget::FillBehind { .. })).map(|(id, _)| id)
}

#[test]
fn bar_shows_after_remove_background_and_after_undoing_back_to_it() {
    let (h, _) = photo();
    assert!(!shown(&h), "a plain pixel layer has the image bar");
    let (mut h, id) = harness();
    assert!(shown(&h), "Remove Background shows the bar");
    assert!(h.query_by_label("Mask properties").is_none(), "in place of the mask bar");
    for generative in ["Generate background", "Import background", "Harmonize", "Enhance edge"] {
        assert!(h.query_by_label(generative).is_none(), "{generative} is left out, not greyed");
    }
    let bar = inspect_task_bar(&mut h);
    assert_eq!(bar["visible"], json!(true), "ui.inspect reports the bar: {bar}");
    let rect: Vec<f32> = bar["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
    let first = left(&h, FILL);
    assert!(first >= rect[0] && first <= rect[2], "the reported bar holds the members: {rect:?}, {first}");

    run(&mut h, "edit.undo", json!({}));
    assert!(!shown(&h), "undoing Remove Background ends the bar");
    run(&mut h, "edit.redo", json!({}));
    assert!(shown(&h), "redoing it brings the bar back");

    // A fill behind the layer (headless, with a colour) is active: no bar. Undoing back to Remove Background shows it.
    run(&mut h, "layer.fillBehind", json!({"color": "#00ff00"}));
    assert!(!shown(&h), "with the fill layer active the bar is not shown");
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(id));
    assert!(shown(&h), "undoing back to the Remove Background step shows the bar again");

    // Another layer ends the state; coming back to the masked layer does not resume it.
    run(&mut h, "layer.new.layer", json!({}));
    assert!(!shown(&h), "another layer, no bar");
    run(&mut h, "layer.select", json!({"layer": id.0}));
    assert!(!shown(&h), "back on the masked layer: not measured, so no bar");
}

#[test]
fn clicking_remove_background_in_history_brings_the_bar_back() {
    use craft::ui::patterns::panels::{HistoryEvent, HistoryKey};

    let (mut h, _) = harness();
    let removed = h.state().session.active().unwrap().history.current_id();
    assert!(shown(&h));
    run(&mut h, "layer.layerMask.delete", json!({}));
    assert!(!shown(&h));
    assert!(!matches!(h.state().ui.task_bar_track.context, crate::state::TaskBarContext::Cutout { .. }));

    crate::panels::history::apply(h.state_mut(), HistoryEvent::Select(HistoryKey::State(removed)));
    assert_eq!(undo_label(&h).as_deref(), Some("State Change"));
    assert!(super::eligible(h.state()));
    h.run_steps(4);
    assert!(shown(&h));
}

#[test]
fn bar_shows_after_remove_background_at_history_states_one() {
    let (mut h, id) = photo();
    h.state_mut().session.active_mut().unwrap().history.max_states = 1;
    h.state_mut().run("layer.removeBackground", json!({})).unwrap();
    settle(&mut h, |h| h.state().session.active().unwrap().history.current_label() == "Remove Background");
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(id).unwrap().mask.is_some(), "Remove Background masks the layer");
    assert_eq!((st.history.past_len(), st.history.undo_label()), (0, None), "limit 1 keeps only the current state");
    assert!(shown(&h), "the bar shows although no past state is kept");
}

#[test]
fn controls_come_left_to_right() {
    let (h, _) = harness();
    let order = [FILL, "Subtract from mask", "Add to mask", "Settings", "More options"];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
}

#[test]
fn no_bar_with_a_selection_or_with_the_bar_hidden() {
    let (mut h, _) = harness();
    run(&mut h, "select.all", json!({}));
    assert!(!shown(&h) && !crate::tools::cutout_task_bar::eligible(h.state()), "a selection shows its own bar");

    let (mut h, _) = harness();
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(3);
    assert!(!shown(&h), "Window > Contextual Task Bar off: no bar");
    assert_eq!(inspect_task_bar(&mut h)["visible"], json!(false));
}

#[test]
fn fill_background_adds_background_1_below_the_layer_on_ok_and_nothing_on_cancel() {
    let (mut h, id) = harness();
    h.state_mut().run("tools.setColors", json!({"foreground": "#ff8800"})).unwrap();
    h.run_steps(2);
    let before = history(&h);
    let doc = h.state().session.active().unwrap().doc.clone();

    h.get_by_label(FILL).click();
    h.run_steps(4);
    let picker = fill_picker(&h).expect("the bucket opens the Color Picker");
    let start = color_picker_ui::testing::current(h.state(), picker).unwrap().color.to_rgb_array();
    assert!((start[0] - 1.0).abs() < 1e-3 && (start[1] - 136.0 / 255.0).abs() < 1e-3 && start[2] < 1e-3, "it opens on the foreground: {start:?}");
    crate::dialogs::testing::cancel(h.state_mut(), picker).unwrap();
    h.run_steps(4);
    assert!(std::sync::Arc::ptr_eq(&doc, &h.state().session.active().unwrap().doc), "Cancel adds nothing");
    assert_eq!(history(&h), before, "Cancel records no step");
    assert!(shown(&h), "the bar comes back after Cancel");

    h.get_by_label(FILL).click();
    h.run_steps(4);
    let picker = fill_picker(&h).expect("the picker opens again");
    color_picker_ui::testing::set_color(h.state_mut(), picker, "#3366cc");
    crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    h.run_steps(4);
    let st = h.state().session.active().unwrap();
    let fill = st.active_layer.expect("the fill layer is active");
    let below = st.doc.layers.iter().position(|l| l.id == fill).unwrap();
    assert_eq!(st.doc.layers.get(below + 1).map(|l| l.id), Some(id), "directly below the masked layer");
    let layer = st.doc.layer(fill).unwrap();
    assert_eq!(layer.name, "Background 1");
    let LayerContent::Fill(Fill::Solid(color)) = layer.content else { panic!("a Solid Color fill layer") };
    assert_eq!(color.to_rgba8()[..3], [0x33, 0x66, 0xcc], "the picked colour");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Background Solid Fill")), "one named step");
    assert!(!shown(&h), "with the fill layer active the bar is not shown");
}

#[test]
fn mask_brushes_pick_the_brush_with_the_mask_colours_and_no_step() {
    let (mut h, _) = harness();
    let before = history(&h);
    for (button, fg, bg) in [("Subtract from mask", 0.0, 1.0), ("Add to mask", 1.0, 0.0)] {
        h.state_mut().ui.tool = Tool::Move;
        h.state_mut().run("tools.setColors", json!({"foreground": "#808080", "background": "#808080"})).unwrap();
        h.run_steps(2);
        h.get_by_label(button).click();
        h.run_steps(4);
        let app = h.state();
        assert_eq!(app.ui.tool, Tool::Brush, "{button}: the Brush tool");
        let (f, b) = (app.session.tools.foreground, app.session.tools.background);
        assert!(f[..3].iter().all(|c| (c - fg).abs() < 1e-3) && b[..3].iter().all(|c| (c - bg).abs() < 1e-3), "{button}: {f:?} on {b:?}");
        assert_eq!(history(&h), before, "{button}: no history step");
        assert!(shown(&h), "{button}: the bar stays with the Brush tool");
    }
}

#[test]
fn settings_set_density_and_feather_and_the_bar_stays() {
    let (mut h, id) = harness();
    open_settings(&mut h);
    assert!(h.query_by_label("Select and Mask…").is_some(), "the popover offers Select and Mask…");
    let before = history(&h);
    type_property(&mut h, "Density", "40");
    assert!((mask(&h, id).density - 0.4).abs() < 1e-4, "density {}", mask(&h, id).density);
    assert_eq!(history(&h), before + 1, "one step");
    type_property(&mut h, "Feather", "5000");
    assert!((mask(&h, id).feather - 1000.0).abs() < 1e-3, "5000 px lands at 1000 px: {}", mask(&h, id).feather);
    assert!(shown(&h), "the bar's own edits keep it");
}

#[test]
fn settings_overlay_choices_switch_the_mask_view_without_a_step() {
    let (mut h, _) = harness();
    let before = history(&h);
    let view = |h: &AppHarness| mask_view_cmds::current(h.state().session.active().unwrap()).map(|v| v.mode);
    let checked = |h: &AppHarness, entry: &str| h.get_by_label(entry).accesskit_node().toggled().is_some_and(|t| t != egui::accesskit::Toggled::False);
    open_settings(&mut h);
    assert!(checked(&h, "On layers") && !checked(&h, "Black and white") && !checked(&h, "Show overlay"), "On layers by default");
    let order = ["Show overlay", "Black and white", "On layers"];
    let ys: Vec<f32> = order.iter().map(|label| top(&h, label)).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "top to bottom {order:?}: {ys:?}");
    for (entry, want) in [("Black and white", Some(MaskViewMode::Gray)), ("Show overlay", Some(MaskViewMode::Overlay)), ("On layers", None)] {
        if h.query_by_label(entry).is_none() {
            open_settings(&mut h);
        }
        h.get_by_label(entry).click();
        h.run_steps(4);
        assert_eq!(view(&h), want, "{entry}");
        assert!(shown(&h), "{entry}: the bar stays");
    }
    assert_eq!(history(&h), before, "views are no history step");
}

#[test]
fn more_menu_lists_the_mask_rows_before_the_bar_rows() {
    let (mut h, _) = harness();
    open_more(&mut h);
    let order =
        ["Reset layer mask", "Invert Mask", "Load as selection", "Disable Mask", "More Properties", "Hide bar", "Reset bar position", "Pin bar position"];
    let ys: Vec<f32> = order.iter().map(|label| top(&h, label)).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "top to bottom {order:?}: {ys:?}");
}

#[test]
fn more_menu_disable_mask_toggles_the_mask() {
    let (mut h, id) = harness();
    open_more(&mut h);
    h.get_by_label("Disable Mask").click();
    h.run_steps(4);
    assert!(!mask(&h, id).enabled, "Disable Mask turns the mask off");
    assert_eq!(undo_label(&h).as_deref(), Some("Disable Layer Mask"));
    assert!(shown(&h), "the bar stays for its layer");
    open_more(&mut h);
    h.get_by_label("Enable Mask").click();
    h.run_steps(4);
    assert!(mask(&h, id).enabled, "the same row turns it back on");
}

/// #23457: the row runs while the bar is drawn; the selection's bar, which shares its id, takes over a pass later.
#[test]
fn more_menu_load_as_selection_hands_over_to_the_selection_bar() {
    let (mut h, _) = harness();
    open_more(&mut h);
    h.get_by_label("Load as selection").click();
    settle(&mut h, |h| h.state().session.active().unwrap().doc.selection.is_some());
    assert!(h.state().session.active().unwrap().doc.selection.is_some(), "the mask is loaded as the selection");
    assert!(!shown(&h), "the bar gives way");
    assert!(h.query_by_label("Modify selection").is_some(), "the selection bar takes its place");
}

#[test]
fn more_menu_invert_and_more_properties() {
    let (mut h, id) = harness();
    let corner = mask(&h, id).value(0, 0);
    open_more(&mut h);
    h.get_by_label("Invert Mask").click();
    h.run_steps(4);
    assert!((mask(&h, id).value(0, 0) - (1.0 - corner)).abs() < 1e-3, "Invert flips the mask, not the pixels");

    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    open_more(&mut h);
    h.get_by_label("More Properties").click();
    h.run_steps(4);
    assert!(crate::panel_docking::is_front(h.state(), "properties"), "More Properties brings the panel forward");
}
