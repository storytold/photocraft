//! #31404: a type tool preset chosen with a committed type layer selected sets the options bar and the next new text,
//! and leaves the layer and the history alone. Selecting the layer again shows the layer's own values.

use craft::behavior::{CancelReason, EditEvent, GestureId, Mixed};
use craft::text::ui::character::CharacterChange;
use craft::text::ui::type_bar::TypeBarChange;
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use super::super::mask_replace_selection_tests::click;
use super::super::{cancel, commit, host, text_layer, values};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The built-in type preset; it sets only the size.
const PRESET: &str = "Body Text 12 pt";

/// A document with the committed 50 pt Inter Bold point text "Big" selected, and the Type tool in hand.
fn big_selected() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Type;
    let big = app.run("type.create", json!({"text": "Big", "x": 40, "y": 80, "font": "Inter", "fontStyle": "Bold", "size": 50})).unwrap()["layer"].as_u64();
    (app, LayerId(big.unwrap()))
}

fn choose(app: &mut PhotocraftApp) {
    assert!(crate::panels::preset_panels::tool_presets::select(app, PRESET));
}

/// The style name and size of the layer's first run.
fn style(app: &PhotocraftApp, id: LayerId) -> (String, f32) {
    let c = text_layer(&app.session.active().unwrap().doc, id).unwrap().char_runs().remove(0).style;
    (c.font_style, c.size_pt)
}

fn shown_size(app: &PhotocraftApp) -> Option<f32> {
    values::bar_character_values(app).size
}

/// Click empty canvas and type "Small"; the new layer.
fn type_small(app: &mut PhotocraftApp) -> LayerId {
    click(app, 220.0, 220.0, Modifiers::NONE);
    host::type_text(app, "Small");
    let edit = app.ui.text_edit.as_ref().expect("a type session");
    assert!(edit.created);
    LayerId(edit.layer)
}

#[test]
fn the_options_bar_and_new_text_follow_the_chosen_preset() {
    let (mut app, big) = big_selected();
    let states = app.session.active().unwrap().history.past_len();
    choose(&mut app);

    let ctx = app.ctx().clone();
    crate::theme::install_fonts(&ctx);
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1600.0, 200.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    let field = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l == "Set font size" || l == "Font size"));
    assert_eq!(field.expect("the size field").accesskit_node().numeric_value(), Some(12.0));

    let app = h.state_mut();
    assert_eq!(app.session.active().unwrap().history.past_len(), states, "choosing a preset is no history state");
    assert_eq!(style(app, big), ("Bold".into(), 50.0));
    let small = type_small(app);
    commit(app);
    assert_eq!(style(app, small), ("Regular".into(), 12.0), "the tool's style and the preset's size, not the layer's");
    assert_eq!(style(app, big), ("Bold".into(), 50.0));

    app.run("layer.select", json!({"layer": big.0, "mode": "replace"})).unwrap();
    assert_eq!(shown_size(app), Some(50.0));
}

/// The layer may still be the active one: a click on its thumbnail selects it again.
#[test]
fn selecting_the_same_layer_again_shows_its_own_values() {
    let (mut app, big) = big_selected();
    choose(&mut app);
    assert_eq!(shown_size(&app), Some(12.0));
    app.run("layer.select", json!({"layer": big.0, "mode": "replace"})).unwrap();
    assert_eq!(shown_size(&app), Some(50.0));
    let small = type_small(&mut app);
    assert_eq!(style(&app, small), ("Bold".into(), 50.0), "new text takes the layer's style again");
}

#[test]
fn the_shown_size_ignores_the_scale_of_the_selected_layer() {
    let (mut app, big) = big_selected();
    app.run("type.edit", json!({"layer": big.0, "transform": [2.0, 0.0, 0.0, 2.0, 40.0, 80.0]})).unwrap();
    assert_eq!(shown_size(&app), Some(100.0));
    choose(&mut app);
    assert_eq!(shown_size(&app), Some(12.0));
}

#[test]
fn new_text_that_leaves_no_layer_keeps_the_preset() {
    let (mut app, _) = big_selected();
    choose(&mut app);
    type_small(&mut app);
    cancel(&mut app);
    assert_eq!(shown_size(&app), Some(12.0));

    app.ui.tool = Tool::HorizontalTypeMask;
    let mask = type_small(&mut app);
    assert_eq!(style(&app, mask).1, 12.0);
    commit(&mut app);
    assert!(text_layer(&app.session.active().unwrap().doc, mask).is_none(), "a Type Mask leaves no layer");
    assert_eq!(shown_size(&app), Some(12.0));

    app.ui.tool = Tool::Type;
    let small = type_small(&mut app);
    assert_eq!(style(&app, small).1, 12.0);
}

/// A size set in the bar still formats the selected layer; a cancelled one leaves the layer at its own size, not at
/// the preset's that the field showed.
#[test]
fn a_bar_gesture_under_a_preset_formats_the_layer_and_its_cancel_restores_it() {
    let change = |size| TypeBarChange::Character(CharacterChange::Size(size));
    let (mut app, big) = big_selected();
    choose(&mut app);
    let states = app.session.active().unwrap().history.past_len();

    let id = GestureId::new(1);
    values::apply_bar_events(&mut app, &[EditEvent::begin(id, Mixed::Same(change(12.0)), "Font size".into(), None), EditEvent::update(id, change(30.0))]);
    assert_eq!(style(&app, big).1, 30.0);
    values::apply_bar_events(&mut app, &[EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(change(12.0))))]);
    assert_eq!(style(&app, big).1, 50.0);
    assert_eq!(app.session.active().unwrap().history.past_len(), states);
    assert_eq!(shown_size(&app), Some(12.0));

    let id = GestureId::new(2);
    values::apply_bar_events(&mut app, &[EditEvent::begin(id, Mixed::Same(change(12.0)), "Font size".into(), None), EditEvent::update(id, change(30.0))]);
    values::apply_bar_events(&mut app, &[EditEvent::commit(id, Mixed::Same(change(12.0)), change(30.0))]);
    assert_eq!(style(&app, big), ("Bold".into(), 30.0));
    assert_eq!(values::bar_character_values(&app).style.as_deref(), Some("Bold"), "the bar describes the formatted layer");
}
