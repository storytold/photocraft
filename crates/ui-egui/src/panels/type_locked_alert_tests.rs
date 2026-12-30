//! #31539: a font size typed in Properties for a fully locked type layer opens the locked-layer alert and changes nothing.

use craft::ui::contract::InsideLabel;
use craft::ui::testing::pointer::part_rect_of_node;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::CONTROLS_LOCKED;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Properties and the app's dialogs over one selected 48 pt type layer, fully locked or not, with the Move tool.
fn app(locked: bool) -> H {
    app_of_size(locked, 48.0)
}

/// [`app`] with a type layer of `size` pt.
fn app_of_size(locked: bool, size: f64) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let layer = app.run("type.create", json!({"x": 100, "y": 100, "text": "Hello World", "size": size})).unwrap()["layer"].clone();
    app.run("layer.select", json!({"layer": layer})).unwrap();
    if locked {
        app.run("layer.lockLayers", json!({"all": true})).unwrap();
    }
    app.ui.tool = crate::state::Tool::Move;
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(800.0, 1600.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::properties::panel(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert_eq!(shown_size(&h), size);
    h
}

fn field(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == "Font size"))
        .expect("the Font size field")
}

fn shown_size(h: &H) -> f64 {
    field(h).accesskit_node().numeric_value().expect("a size").round()
}

fn button(h: &mut H, pos: egui::Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// Types `text` into the field and leaves it with Tab.
fn type_size(h: &mut H, text: &str) {
    let at = field(h).rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    button(h, at, true);
    button(h, at, false);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// Drags the mark inside the field to the right.
fn drag_mark(h: &mut H) {
    let (node, _) = field(h).accesskit_node().locate();
    let from = part_rect_of_node(h.state().ctx(), node, InsideLabel::PART).expect("the size mark").center();
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, true);
    for step in 1..=10 {
        h.event(Event::PointerMoved(from + vec2(step as f32 * 3.0, 0.0)));
        h.run_steps(1);
    }
    button(h, from + vec2(30.0, 0.0), false);
    h.run_steps(4);
}

fn alerts(h: &H) -> Vec<String> {
    let dialogs = h.state().framework.dialogs.open_dialogs();
    dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// What must stay: the document, its history and the size kept for new type.
fn kept(h: &H) -> (std::sync::Arc<photocraft_doc::Document>, usize, f32) {
    let app = h.state();
    let state = app.session.active().unwrap();
    (state.doc.clone(), state.history.past_len(), app.ui.tool_options.type_size)
}

/// Runs `edit` on a locked layer and expects one locked-layer alert and nothing else.
fn refused(edit: impl FnOnce(&mut H)) {
    let mut h = app(true);
    let before = kept(&h);
    edit(&mut h);
    assert_eq!(alerts(&h), [CONTROLS_LOCKED]);
    let after = kept(&h);
    assert!(std::sync::Arc::ptr_eq(&before.0, &after.0), "the text is unchanged");
    assert_eq!((before.1, before.2), (after.1, after.2), "no history state, and new type keeps its size");
    let open = crate::dialogs::alerts::alerts(h.state());
    crate::dialogs::testing::confirm(h.state_mut(), open[0]).unwrap();
    h.run_steps(4);
    assert_eq!(alerts(&h), Vec::<String>::new());
    assert_eq!(shown_size(&h), 48.0, "the field shows the old size again");
}

#[test]
fn a_size_typed_for_a_locked_layer_opens_one_alert() {
    refused(|h| type_size(h, "30"));
    // Out of range as well: the lock is what stops it.
    refused(|h| type_size(h, "5000"));
}

/// At the largest size an entry past it ends with the size there was, and the lock is still what stops it.
#[test]
fn a_size_past_the_largest_one_opens_the_locked_alert_too() {
    let mut h = app_of_size(true, 1296.0);
    type_size(&mut h, "5000");
    assert_eq!(alerts(&h), [CONTROLS_LOCKED]);
}

#[test]
fn a_drag_on_the_size_mark_of_a_locked_layer_opens_one_alert() {
    refused(drag_mark);
}

#[test]
fn leaving_the_field_without_a_new_size_opens_no_alert() {
    let mut h = app(true);
    type_size(&mut h, "48");
    assert_eq!(alerts(&h), Vec::<String>::new());
}

#[test]
fn an_unlocked_layer_takes_the_size() {
    let mut h = app(false);
    type_size(&mut h, "30");
    assert_eq!(shown_size(&h), 30.0);
    drag_mark(&mut h);
    assert!(shown_size(&h) > 30.0, "the drag reaches the mark");
    assert_eq!(alerts(&h), Vec::<String>::new());
}
