use super::*;
use egui::accesskit::{Role, Toggled};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};
use photocraft_engine::Session;
use photocraft_geom::Rect;

const SOURCE_LABEL: &str = "Use Selection in Source to Calculate Colors";
const TARGET_LABEL: &str = "Use Selection in Target to Calculate Adjustment";

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn session(source_selected: bool, target_selected: bool) -> Session {
    let mut session = Session::new();
    for (name, colors, selected) in
        [("Source", [[0.2, 0.35, 0.8, 1.0], [0.6, 0.8, 0.2, 1.0]], source_selected), ("Target", [[0.8, 0.5, 0.2, 1.0], [0.3, 0.4, 0.75, 1.0]], target_selected)]
    {
        let mut doc = Document::with_background(name, Size::new(16, 16), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let surface = doc.layers[0].surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 8, 16), &colors[0]);
        surface.fill_rect(Rect::new(8, 0, 16, 16), &colors[1]);
        session.add_document(doc, None);
        if selected {
            session.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 16, "antiAlias": false})).unwrap();
        }
    }
    session
}

fn open(session: Session) -> (AppHarness, DialogId) {
    let mut app = PhotocraftApp::new(session, Default::default());
    app.sync_views();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = super::open(h.state_mut(), MATCH_COLOR).unwrap();
    h.run_steps(4);
    (h, id)
}

fn source(h: &mut AppHarness, id: DialogId, index: &str) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "source", json!(index)).unwrap();
    h.run_steps(3);
}

fn sent(h: &AppHarness, id: DialogId) -> Value {
    command_params(MATCH_COLOR, h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields())
}

fn assert_checkbox(h: &AppHarness, label: &str, enabled: bool, checked: bool) {
    let control = h.get_by_role_and_label(Role::CheckBox, label);
    let node = control.accesskit_node();
    assert_eq!(!node.is_disabled(), enabled, "{label} availability");
    assert_eq!(node.toggled(), Some(if checked { Toggled::True } else { Toggled::False }), "{label} state");
}

#[test]
fn unavailable_selection_checkboxes_expose_their_checked_state_but_send_false() {
    for selected in [false, true] {
        let (mut h, id) = open(session(false, selected));
        for label in [SOURCE_LABEL, TARGET_LABEL] {
            assert_checkbox(&h, label, false, selected);
        }
        let params = sent(&h, id);
        assert_eq!(params["useSelectionInSource"], false);
        assert_eq!(params["useSelectionInTarget"], false);

        source(&mut h, id, "0");
        for label in [SOURCE_LABEL, TARGET_LABEL] {
            assert_checkbox(&h, label, selected, false);
        }
    }
}

#[test]
fn an_explicit_checkbox_edit_survives_disabling_and_reenabling() {
    let (mut h, id) = open(session(true, true));
    source(&mut h, id, "0");
    h.get_by_role_and_label(Role::CheckBox, SOURCE_LABEL).click();
    h.run_steps(3);
    assert_checkbox(&h, SOURCE_LABEL, true, false);
    assert_checkbox(&h, TARGET_LABEL, true, true);

    source(&mut h, id, "-1");
    assert_checkbox(&h, SOURCE_LABEL, false, true);
    assert_eq!(sent(&h, id)["useSelectionInTarget"], false);

    source(&mut h, id, "0");
    assert_checkbox(&h, SOURCE_LABEL, true, false);
    assert_checkbox(&h, TARGET_LABEL, true, true);
    assert_eq!(sent(&h, id)["useSelectionInSource"], false);
    assert_eq!(sent(&h, id)["useSelectionInTarget"], true);
}

/// CodeRabbit on #26601: the Ignore Selection row shows greyed and unchecked without a target selection, so OK sends
/// false for it too, not the checked value behind the display.
#[test]
fn ignore_selection_sends_false_once_the_target_selection_is_gone() {
    let (mut h, id) = open(session(true, true));
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "ignoreSelection", json!(true)).unwrap();
    h.run_steps(3);
    assert_eq!(sent(&h, id)["ignoreSelection"], true, "enabled with a target selection");
    h.state_mut().session.execute("select.deselect", json!({})).unwrap();
    h.state_mut().sync_views();
    h.run_steps(4);
    assert_eq!(sent(&h, id)["ignoreSelection"], false, "greyed and unchecked without one");
}

#[test]
fn mixed_selection_choices_are_remembered_on_ok() {
    let (mut h, initial) = open(session(false, true));
    source(&mut h, initial, "0");
    assert_checkbox(&h, SOURCE_LABEL, true, false);
    assert_checkbox(&h, TARGET_LABEL, true, false);
    h.get_by_role_and_label(Role::CheckBox, TARGET_LABEL).click();
    h.run_steps(3);
    assert_eq!(sent(&h, initial)["useSelectionInTarget"], true);

    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, initial).unwrap();
    h.run_steps(4);
    let reopened = super::open(h.state_mut(), MATCH_COLOR).unwrap();
    source(&mut h, reopened, "0");
    assert_checkbox(&h, SOURCE_LABEL, true, false);
    assert_checkbox(&h, TARGET_LABEL, true, true);
    assert_eq!(sent(&h, reopened)["useSelectionInTarget"], true);

    h.get_by_role_and_label(Role::CheckBox, TARGET_LABEL).click();
    h.run_steps(3);
    assert_eq!(sent(&h, reopened)["useSelectionInTarget"], false);
    crate::dialogs::cancel(h.state_mut(), &ctx, reopened).unwrap();
    h.run_steps(4);

    let after_cancel = super::open(h.state_mut(), MATCH_COLOR).unwrap();
    source(&mut h, after_cancel, "0");
    assert_checkbox(&h, TARGET_LABEL, true, true);
}

#[test]
fn confirming_the_dialog_defaults_matches_explicit_selection_flags() {
    let (mut h, id) = open(session(true, true));
    source(&mut h, id, "0");
    for label in [SOURCE_LABEL, TARGET_LABEL] {
        assert_checkbox(&h, label, true, true);
    }
    let params = sent(&h, id);
    assert_eq!(params["useSelectionInSource"], true);
    assert_eq!(params["useSelectionInTarget"], true);

    let mut explicit = session(true, true);
    explicit.execute(MATCH_COLOR, json!({"source": 0, "useSelectionInSource": true, "useSelectionInTarget": true})).unwrap();
    let mut omitted = session(true, true);
    omitted.execute(MATCH_COLOR, json!({"source": 0})).unwrap();
    let mut off = session(true, true);
    off.execute(MATCH_COLOR, json!({"source": 0, "useSelectionInSource": false, "useSelectionInTarget": false})).unwrap();
    let pixels = |session: &Session| {
        let doc = &session.active().unwrap().doc;
        photocraft_compose::render(doc, doc.bounds()).into_px()
    };
    assert_eq!(pixels(&off), pixels(&omitted), "missing script flags remain false");
    assert_ne!(pixels(&explicit), pixels(&off), "the fixture must distinguish the defaults from whole-layer statistics");

    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert_eq!(pixels(&h.state().session), pixels(&explicit));
}

#[test]
fn confirming_after_color_range_uses_the_new_selection_without_a_frame() {
    let mut initial = session(true, false);
    initial
        .edit("Color Range fixture", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(0, 0, 8, 16), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let (mut h, id) = open(initial);
    source(&mut h, id, "0");
    assert_eq!(sent(&h, id)["useSelectionInTarget"], false);

    let ctx = h.ctx.clone();
    let control = |h: &mut AppHarness, method: &str, params: Value| {
        let (request, _) = crate::control::ControlRequest::new(method, params);
        let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else {
            panic!("{method} should finish immediately");
        };
        assert_eq!(reply["ok"], true, "{method}: {reply}");
        reply["result"].clone()
    };
    let range = control(&mut h, "ui.dialog.open", json!({"kind": "command", "command": "select.colorRange"}))["dialog"].clone();
    control(&mut h, "ui.dialog.set", json!({"dialog": range, "field": "select", "value": "reds"}));
    control(&mut h, "ui.dialog.confirm", json!({"dialog": range, "wait": false}));
    let selection = h.state().session.active().unwrap().doc.selection.as_ref().expect("Color Range created a selection");
    assert!(selection.sample_channel(2, 4, 0) > 0.9 && selection.sample_channel(12, 4, 0) < 0.1);

    let pixels = |session: &Session| {
        let doc = &session.active().unwrap().doc;
        photocraft_compose::render(doc, doc.bounds()).into_px()
    };
    let expected = |selection| {
        let mut session = Session::new();
        for st in h.state().session.documents() {
            session.add_document((*st.doc).clone(), None);
        }
        session.execute(MATCH_COLOR, json!({"source": 0, "useSelectionInSource": selection, "useSelectionInTarget": selection})).unwrap();
        pixels(&session)
    };
    let with_selections = expected(true);
    assert_ne!(with_selections, expected(false), "the fixture distinguishes selected from whole-layer statistics");

    // No dialog or editor frame runs between Color Range's OK and Match Color's OK.
    control(&mut h, "ui.dialog.confirm", json!({"dialog": id.value().to_string(), "wait": false}));
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
    assert_eq!(pixels(&h.state().session), with_selections);
}
