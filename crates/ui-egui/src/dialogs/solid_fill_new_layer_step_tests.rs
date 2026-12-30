//! Layer › New Fill Layer › Solid Color… asks with the New Layer step first and goes on to the Color Picker; the
//! Layers panel's fill button opens the picker at once, and with Alt held asks first too (#26628).

use photocraft_doc::{BlendMode, Fill, LabelColor, Layer, LayerContent, LayerId};
use serde_json::{Value, json};

use super::testing::{fields, set, top};
use crate::PhotocraftApp;
use crate::color_picker_ui::{self, PickTarget};

const SOLID_COLOR: &str = "layer.newFillLayer.solidColor";
const STEP: &str = "newFillLayerStep:layer.newFillLayer.solidColor";

/// An app with a white document and two pixel layers above the Background: "Top" over "Base", with "Base" targeted.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    let base = app.run("layer.new.layer", json!({"name": "Base"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    app.run("layer.select", json!({"layer": base})).unwrap();
    app.sync_views();
    app
}

/// Runs the command as the Layer menu's row does: through `invoke`, with no parameters.
fn menu(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, SOLID_COLOR, json!({})).unwrap();
}

/// Chooses Solid Color… from the Layers panel's fill button, with Alt held or not.
fn panel(app: &mut PhotocraftApp, alt: bool) {
    let ctx = app.ctx().clone();
    ctx.input_mut(|i| i.modifiers.alt = alt);
    crate::panels::layers_events::run_actions(app, &ctx, vec![(SOLID_COLOR.to_string(), Value::Null)]);
    ctx.input_mut(|i| i.modifiers.alt = false);
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.layers.iter().map(|l| l.name.to_string()).collect()
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().into_iter().map(|e| e.to_string()).collect()
}

fn active(app: &PhotocraftApp) -> &Layer {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn step_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.stack().top().is_some_and(|id| {
        use craft::ui::dialog::StackDialog as _;
        app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).is_some_and(|d| d.key() == Some(STEP))
    })
}

/// The picker of a new Solid Color fill, when it is the top dialog.
fn picker(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    let id = color_picker_ui::top(app)?;
    matches!(color_picker_ui::target(app, id), Some(PickTarget::NewSolidFill { .. })).then_some(id)
}

fn ok_step(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let id = top(app);
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The step's fields are at the defaults of the reference application.
fn assert_defaults(app: &PhotocraftApp, name: &str) {
    let f = fields(app, top(app));
    assert_eq!(f.text("name"), Some(name), "the fill's numbered default name");
    assert_eq!(f.text("color").and_then(LabelColor::from_id), Some(LabelColor::None));
    assert_eq!(f.bool("clipToPrevious"), Some(false));
    assert_eq!(super::mode(f), BlendMode::Normal);
    assert_eq!(f.number("opacity"), Some(100.0));
    assert!(f.bool("fillNeutral").is_none(), "no neutral fill row for a fill layer");
}

#[test]
fn the_menu_entry_asks_with_new_layer_first_and_ok_goes_on_to_the_picker() {
    let mut app = app();
    let (layers, states) = (names(&app), history(&app));
    menu(&mut app);
    assert!(step_open(&app), "the New Layer step is open");
    assert!(picker(&app).is_none(), "no picker before the step's OK");
    assert_defaults(&app, "Color Fill 1");

    ok_step(&mut app);
    assert!(!step_open(&app));
    assert!(picker(&app).is_some(), "the step's OK opens the picker of a new Solid Color fill");
    assert_eq!((names(&app), history(&app)), (layers, states), "no layer and no history state before the picker's OK");
}

#[test]
fn cancel_in_the_step_makes_nothing() {
    let mut app = app();
    let (layers, states) = (names(&app), history(&app));
    menu(&mut app);
    assert!(step_open(&app), "the New Layer step is open");
    let ctx = app.ctx().clone();
    let id = top(&app);
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(!step_open(&app));
    assert!(picker(&app).is_none(), "Cancel does not go on to the picker");
    assert_eq!((names(&app), history(&app)), (layers, states), "no layer and no history state");
}

#[test]
fn the_step_values_make_the_layer_in_one_history_state() {
    let mut app = app();
    let (layers, states) = (names(&app), history(&app));
    menu(&mut app);
    let id = top(&app);
    set(&mut app, id, "name", json!("Fill X")).unwrap();
    set(&mut app, id, "color", json!("red")).unwrap();
    set(&mut app, id, "clipToPrevious", json!(true)).unwrap();
    set(&mut app, id, "mode", json!("multiply")).unwrap();
    set(&mut app, id, "opacity", json!(50)).unwrap();
    ok_step(&mut app);
    let picker = picker(&app).expect("the picker");
    color_picker_ui::testing::set_color(&mut app, picker, "#336699");
    crate::dialogs::testing::confirm(&mut app, picker).unwrap();

    let layer = active(&app);
    let LayerContent::Fill(Fill::Solid(color)) = layer.content else { panic!("a Solid Color fill is the active layer") };
    assert_eq!(color.to_rgba8()[..3], [0x33, 0x66, 0x99], "the picked colour");
    assert_eq!(layer.name, "Fill X");
    assert_eq!(layer.label, LabelColor::Red);
    assert_eq!(layer.blend, BlendMode::Multiply);
    assert!((layer.opacity - 0.5).abs() < 1e-6, "{}", layer.opacity);
    assert!(layer.clipped, "clipped to Base below it");
    // Directly above the layer that was active, below the one that was above it.
    let mut expected = layers.clone();
    let base = expected.iter().position(|n| n == "Base").unwrap();
    expected.insert(base + 1, "Fill X".into());
    assert_eq!(names(&app), expected);
    let now = history(&app);
    assert_eq!(now.len(), states.len() + 1, "one history state: {now:?}");
    assert_eq!(now.last().map(String::as_str), Some("New Color Fill Layer"));
}

#[test]
fn the_step_remembers_nothing() {
    let mut app = app();
    menu(&mut app);
    let id = top(&app);
    set(&mut app, id, "name", json!("Fill X")).unwrap();
    set(&mut app, id, "color", json!("red")).unwrap();
    set(&mut app, id, "clipToPrevious", json!(true)).unwrap();
    set(&mut app, id, "mode", json!("multiply")).unwrap();
    set(&mut app, id, "opacity", json!(50)).unwrap();
    ok_step(&mut app);
    let picker = picker(&app).expect("the picker");
    crate::dialogs::testing::confirm(&mut app, picker).unwrap();
    assert_eq!(active(&app).name, "Fill X");

    menu(&mut app);
    assert!(step_open(&app));
    assert_defaults(&app, "Color Fill 1");
}

#[test]
fn the_layers_panel_button_opens_the_picker_at_once_and_asks_first_with_alt() {
    let mut app = app();
    panel(&mut app, false);
    assert!(!step_open(&app), "the panel button asks nothing");
    let direct = picker(&app).expect("the picker opens at once");
    crate::dialogs::testing::cancel(&mut app, direct).unwrap();

    panel(&mut app, true);
    assert!(step_open(&app), "with Alt held the New Layer step comes first");
    assert!(picker(&app).is_none());
    assert_defaults(&app, "Color Fill 1");
}

/// A step whose picker was cancelled leaves nothing behind: the next fill made from the panel has the defaults.
#[test]
fn values_of_a_cancelled_picker_do_not_reach_the_next_fill() {
    let mut app = app();
    menu(&mut app);
    let id = top(&app);
    set(&mut app, id, "name", json!("Fill X")).unwrap();
    set(&mut app, id, "mode", json!("multiply")).unwrap();
    ok_step(&mut app);
    let cancelled = picker(&app).expect("the picker");
    crate::dialogs::testing::cancel(&mut app, cancelled).unwrap();

    panel(&mut app, false);
    let direct = picker(&app).expect("the picker");
    crate::dialogs::testing::confirm(&mut app, direct).unwrap();
    let layer = active(&app);
    assert_eq!((layer.name.as_str(), layer.blend, layer.clipped), ("Color Fill 1", BlendMode::Normal, false));
}

#[test]
fn the_command_takes_the_layer_properties_headless_and_refuses_bad_ones() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let layer = |s: &photocraft_engine::Session, id: &Value| s.active().unwrap().doc.layer(LayerId(id["layer"].as_u64().unwrap())).unwrap().clone();

    // Without the new parameters the result is the one the command always gave.
    let plain = s.execute(SOLID_COLOR, json!({"color": "#336699"})).unwrap();
    let plain = layer(&s, &plain);
    assert_eq!((plain.name.as_str(), plain.label, plain.blend, plain.clipped), ("Color Fill 1", LabelColor::None, BlendMode::Normal, false));
    assert!((plain.opacity - 1.0).abs() < 1e-6);

    let made = s
        .execute(SOLID_COLOR, json!({"color": "#336699", "name": "Tint", "labelColor": "violet", "mode": "Screen", "opacity": 0.25, "clipped": true}))
        .unwrap();
    let made = layer(&s, &made);
    assert_eq!((made.name.as_str(), made.label, made.blend, made.clipped), ("Tint", LabelColor::Violet, BlendMode::Screen, true));
    assert!((made.opacity - 0.25).abs() < 1e-6);

    let layers = s.active().unwrap().doc.walk().len();
    let before = s.active().unwrap().history.entries().len();
    for bad in [
        json!({"name": 7}),
        json!({"labelColor": "plaid"}),
        json!({"labelColor": 3}),
        json!({"mode": "Sparkle"}),
        json!({"mode": "Pass Through"}),
        json!({"opacity": 1.5}),
        json!({"opacity": -0.1}),
        json!({"opacity": "half"}),
        json!({"clipped": "yes"}),
    ] {
        assert!(matches!(s.execute(SOLID_COLOR, bad.clone()), Err(photocraft_engine::EngineError::BadParams { .. })), "{bad} is refused");
        assert_eq!(s.active().unwrap().history.entries().len(), before);
    }
    assert_eq!(s.active().unwrap().doc.walk().len(), layers, "a refused call makes no layer");
}

#[test]
fn a_refused_fill_leaves_a_moved_selection_floating() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
    app.run("select.float", json!({"dx": 1, "dy": 0})).unwrap();
    let before = history(&app);
    let offset = app.session.active().unwrap().floating.as_ref().unwrap().offset;
    let result = app.session.execute(SOLID_COLOR, json!({"opacity": 1.5}));
    assert!(matches!(result, Err(photocraft_engine::EngineError::BadParams { .. })));
    assert_eq!(history(&app), before);
    assert_eq!(app.session.active().unwrap().floating.as_ref().unwrap().offset, offset);
}

#[test]
fn explicit_unclipped_fill_goes_above_the_existing_clipping_stack() {
    let mut app = app();
    let base = active(&app).id;
    app.run(SOLID_COLOR, json!({"name": "Clipped", "clipped": true})).unwrap();
    let clipped = active(&app).id;
    app.run("layer.select", json!({"layer": base.0})).unwrap();
    app.run(SOLID_COLOR, json!({"name": "Free", "clipped": false})).unwrap();
    assert!(!active(&app).clipped);
    assert!(app.session.active().unwrap().doc.layer(clipped).unwrap().clipped);
    let layers = names(&app);
    assert_eq!(&layers[layers.len() - 4..], ["Base", "Clipped", "Free", "Top"]);
}

/// The real window on [`app`]'s document, for the Layers panel's fill button and its menu.
fn window() -> crate::layers_panel_nodes::H {
    let mut s = photocraft_engine::Session::new();
    s.edit_prefs(|prefs| prefs.general.auto_show_home_screen = false);
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Base"})).unwrap();
    crate::layers_panel_nodes::harness(s)
}

/// Presses the Layers panel's fill button with `opening` held, lets the modifiers go, then picks Solid Color… from the
/// menu it opened with `picking` held.
fn pick_from_the_fill_menu(h: &mut crate::layers_panel_nodes::H, opening: egui::Modifiers, picking: egui::Modifiers) {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    let button = h.get_by_role_and_label(Role::TabPanel, "Layers").get_by_role_and_label(Role::Button, "Create new fill or adjustment layer").rect().center();
    crate::layers_panel_nodes::click(h, button, opening);
    let row = crate::layers_panel_nodes::menu_item(h, "Solid Color…").expect("the fill menu is open");
    crate::layers_panel_nodes::click(h, row, picking);
}

/// The fill button's own menu, not `run_actions` alone: Alt is the one held when the button was pressed, and the menu
/// stays open after Alt is let go.
#[test]
fn alt_on_the_press_of_the_fill_button_asks_first_from_its_menu() {
    let mut h = window();
    pick_from_the_fill_menu(&mut h, egui::Modifiers::ALT, egui::Modifiers::NONE);
    assert!(step_open(h.state()), "Alt held on the button's press: the New Layer step comes first");
    assert!(picker(h.state()).is_none());

    let mut h = window();
    pick_from_the_fill_menu(&mut h, egui::Modifiers::NONE, egui::Modifiers::NONE);
    assert!(!step_open(h.state()), "without Alt the button asks nothing");
    assert!(picker(h.state()).is_some(), "the picker opens at once");

    // Alt pressed only once the menu is open is not the measured case: the picker opens at once, as it always did.
    let mut h = window();
    pick_from_the_fill_menu(&mut h, egui::Modifiers::NONE, egui::Modifiers::ALT);
    assert!(!step_open(h.state()) && picker(h.state()).is_some());
}

/// The step's unticked box is not "above the clipping stack": the fill joins the stack its slot is in, as it did before
/// the step existed and as Layer › New › Layer does.
#[test]
fn the_menu_defaults_join_the_clipping_stack_of_the_active_base() {
    let mut app = app();
    let base = active(&app).id;
    app.run(SOLID_COLOR, json!({"name": "Clipped", "clipped": true})).unwrap();
    let clipped = active(&app).id;
    app.run("layer.select", json!({"layer": base.0})).unwrap();

    menu(&mut app);
    ok_step(&mut app);
    let picker = picker(&app).expect("the picker");
    crate::dialogs::testing::confirm(&mut app, picker).unwrap();
    let made = active(&app).clone();
    assert!(made.clipped, "the fill joins the stack");
    assert!(app.session.active().unwrap().doc.layer(clipped).unwrap().clipped, "the stack stays whole");
    let layers = names(&app);
    let at = |name: &str| layers.iter().position(|l| l == name).unwrap();
    assert!(at("Base") < at(&made.name) && at(&made.name) < at("Clipped"), "directly above the base: {layers:?}");
}

/// What a recorded step holds of the New Layer values is not measured: it stays the colour alone, so each replay names
/// the fill by the next number.
#[test]
fn a_recorded_step_keeps_the_colour_and_not_the_new_layer_values() {
    let mut app = app();
    app.run("actions.record", json!({"name": "Fill"})).unwrap();
    menu(&mut app);
    let id = top(&app);
    set(&mut app, id, "mode", json!("multiply")).unwrap();
    ok_step(&mut app);
    let picker = picker(&app).expect("the picker");
    crate::dialogs::testing::confirm(&mut app, picker).unwrap();
    assert_eq!((active(&app).name.as_str(), active(&app).blend), ("Color Fill 1", BlendMode::Multiply), "the layer itself has the step's values");
    app.run("actions.stop", json!({})).unwrap();

    let action = app.run("actions.get", json!({"action": "Fill"})).unwrap();
    let step = action["steps"].as_array().unwrap().iter().find(|step| step[0] == SOLID_COLOR).expect("the fill is recorded");
    assert!(step[1].get("color").is_some(), "{step}");
    for key in ["name", "labelColor", "mode", "opacity", "clipped"] {
        assert!(step[1].get(key).is_none(), "`{key}` is not recorded: {step}");
    }
}

/// A mode the New Layer step greys for the document is refused headless too, as `layer.new.layer` refuses it.
#[test]
fn a_mode_the_step_greys_for_the_document_is_refused() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "grayscale", "depth": 32})).unwrap();
    let doc = &s.active().unwrap().doc;
    let greyed = photocraft_engine::pixel_fill::greyed_layer_modes(doc.mode, doc.depth);
    assert!(greyed.contains(&BlendMode::Screen), "Screen is greyed here");
    let layers = s.active().unwrap().doc.walk().len();
    let err = s.execute(SOLID_COLOR, json!({"mode": "Screen"})).expect_err("a greyed mode is refused");
    assert!(matches!(err, photocraft_engine::EngineError::BadParams { .. }), "{err}");
    assert_eq!(s.active().unwrap().doc.walk().len(), layers, "no layer is made");
    s.execute(SOLID_COLOR, json!({"mode": "Multiply"})).expect("a mode the step offers still works");
}
