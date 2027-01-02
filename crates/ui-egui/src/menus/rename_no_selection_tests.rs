//! #30553: Layer › Rename Layer with no layer selected selects the top eligible
//! layer and opens its inline name editor at once. Hidden top layers work the
//! same; a group, artboard or lone Background as the top layer keeps today's
//! greyed entry. Scripted `layer.renameLayer` with a name and no selection
//! still errors, as before.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::layers_panel_nodes::{H, harness};

const RENAME: &str = "layer.renameLayer";

fn make_app(new: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", new).unwrap();
    app
}

fn enabled(app: &PhotocraftApp) -> bool {
    crate::menus::row(&crate::menus::menu_rows(app), RENAME).expect("in the Layer menu").enabled
}

fn new_layer(app: &mut PhotocraftApp, name: &str) -> LayerId {
    let id = app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().expect("a layer id");
    LayerId(id)
}

fn deselect(app: &mut PhotocraftApp) {
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().selected_layers().is_empty());
}

fn invoke_app(app: &mut PhotocraftApp, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, RENAME, params).unwrap();
}

fn invoke_app_result(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, RENAME, params)
}

/// A session with "Bottom" under "Top" and no layer selected.
fn session(top_hidden: bool) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Bottom"})).unwrap();
    let top = s.execute("layer.new.layer", json!({"name": "Top"})).unwrap()["layer"].as_u64().unwrap();
    if top_hidden {
        s.execute("layer.hideLayers", json!({"layer": top})).unwrap();
    }
    s.execute("select.deselectLayers", json!({})).unwrap();
    assert!(s.active().unwrap().selected_layers().is_empty());
    s
}

fn invoke_harness(h: &mut H) {
    let ctx = h.ctx.clone();
    let (request, _) = ControlRequest::new("ui.menu.invoke", json!({"id": RENAME}));
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(6);
}

fn field_holding<'a>(h: &'a H, name: &'a str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(Role::TextInput).find(|node| node.accesskit_node().value().as_deref() == Some(name))
}

fn press(h: &mut H, key: Key) {
    h.key_press_modifiers(Modifiers::NONE, key);
    h.run_steps(6);
}

fn top_name_and_history(h: &H) -> (String, usize, Option<String>) {
    let st = h.state().session.active().unwrap();
    let top = st.doc.layers.last().unwrap();
    (top.name.clone(), st.history.entries().len(), st.history.entries().last().cloned())
}

#[test]
fn no_selection_selects_the_top_layer_and_opens_its_editor() {
    let mut h = harness(session(false));
    invoke_harness(&mut h);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.selected_layers(), &[st.doc.layers.last().unwrap().id], "the top layer is selected");
    assert!(field_holding(&h, "Top").is_some(), "the name field is open on the top layer");
    assert!(h.query_all_by_label_contains("Create a new layer").next().is_some(), "the Layers panel is shown");
    let (_, before, _) = top_name_and_history(&h);
    h.event(egui::Event::Text("Renamed".into()));
    h.run_steps(2);
    press(&mut h, Key::Enter);
    let (name, after, last) = top_name_and_history(&h);
    assert_eq!(name, "Renamed");
    assert_eq!(after, before + 1, "Enter records one state");
    assert_eq!(last.as_deref(), Some("Name Change"));
    assert!(field_holding(&h, "Renamed").is_none(), "Enter closes the field");
}

#[test]
fn escape_after_no_selection_records_nothing() {
    let mut h = harness(session(false));
    invoke_harness(&mut h);
    assert!(field_holding(&h, "Top").is_some());
    let before = top_name_and_history(&h);
    h.event(egui::Event::Text("Changed".into()));
    h.run_steps(2);
    press(&mut h, Key::Escape);
    assert_eq!(top_name_and_history(&h), before, "Escape keeps the name and history");
    assert!(field_holding(&h, "Top").is_none() && field_holding(&h, "Changed").is_none(), "Escape closes the field");
}

#[test]
fn a_hidden_top_layer_is_selected_and_renamed() {
    let mut h = harness(session(true));
    invoke_harness(&mut h);
    let st = h.state().session.active().unwrap();
    assert!(!st.doc.layers.last().unwrap().visible);
    assert_eq!(st.selected_layers(), &[st.doc.layers.last().unwrap().id]);
    assert!(field_holding(&h, "Top").is_some());
    press(&mut h, Key::Escape);
}

#[test]
fn availability_follows_the_top_eligible_layer() {
    let only_background = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    assert!(!enabled(&only_background), "a lone Background stays greyed");
    let mut app = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    new_layer(&mut app, "Bottom");
    let top = new_layer(&mut app, "Top");
    deselect(&mut app);
    assert!(enabled(&app), "an ordinary top layer enables it with no selection");
    app.run("layer.select", json!({"layer": top.0, "mode": "replace"})).unwrap();
    assert!(enabled(&app), "an existing selection keeps it enabled");
    deselect(&mut app);
    app.run("layer.new.group", json!({})).unwrap();
    deselect(&mut app);
    assert!(!enabled(&app), "a group on top keeps today's greyed entry");
    let mut board = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    new_layer(&mut board, "Bottom");
    board.run("layer.new.artboard", json!({"rect": [0, 0, 20, 20]})).unwrap();
    deselect(&mut board);
    assert!(!enabled(&board), "an artboard on top keeps today's greyed entry");
}

#[test]
fn an_already_open_editor_is_left_alone() {
    let mut app = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    let bottom = new_layer(&mut app, "Bottom");
    let top = new_layer(&mut app, "Top");
    deselect(&mut app);
    app.layers_rename = Some(bottom);
    assert!(enabled(&app));
    invoke_app(&mut app, json!({}));
    assert_eq!(app.layers_rename, Some(bottom), "the open editor is not replaced");
    assert!(app.session.active().unwrap().selected_layers().is_empty(), "nothing is selected");
    assert_ne!(app.layers_rename, Some(top));
}

#[test]
fn explicit_layer_and_scripted_name_keep_their_routes() {
    let mut app = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    let bottom = new_layer(&mut app, "Bottom");
    new_layer(&mut app, "Top");
    deselect(&mut app);
    invoke_app(&mut app, json!({"layer": bottom.0}));
    assert_eq!(app.layers_rename, Some(bottom), "an explicit layer opens its editor");
    assert!(app.session.active().unwrap().selected_layers().is_empty(), "no fallback selection");
    let mut scripted = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    new_layer(&mut scripted, "Bottom");
    deselect(&mut scripted);
    assert!(scripted.run(RENAME, json!({"name": "Scripted"})).is_err(), "a scripted name with no selection still errors");
    assert_eq!(scripted.session.active().unwrap().doc.layers.last().unwrap().name, "Bottom");
}

#[test]
fn explicit_and_selected_targets_retarget_an_already_open_editor() {
    let mut app = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    let bottom = new_layer(&mut app, "Bottom");
    let top = new_layer(&mut app, "Top");
    deselect(&mut app);
    app.layers_rename = Some(bottom);
    invoke_app(&mut app, json!({"layer": top.0}));
    assert_eq!(app.layers_rename, Some(top), "an explicit target retargets the open editor, as on base");
    app.layers_rename = Some(bottom);
    app.run("layer.select", json!({"layer": top.0, "mode": "replace"})).unwrap();
    invoke_app(&mut app, json!({}));
    assert_eq!(app.layers_rename, Some(top), "a selected target retargets the open editor, as on base");
}

#[test]
fn a_home_rejection_with_no_selection_selects_nothing() {
    let mut app = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    new_layer(&mut app, "Bottom");
    new_layer(&mut app, "Top");
    deselect(&mut app);
    crate::canvas::start_screen::toggle_home(&mut app);
    assert!(app.home_screen_up(), "Home is up over the document");
    assert!(invoke_app_result(&mut app, json!({})).is_err(), "Home rejects the rename");
    let st = app.session.active().unwrap();
    assert!(st.selected_layers().is_empty(), "the rejected fallback selects no layer");
    assert_eq!(app.layers_rename, None, "no editor opens");
}

#[test]
fn an_open_editor_survives_the_bare_action_after_its_request_is_taken() {
    let mut h = harness(session(false));
    let bottom = h.state().session.active().unwrap().doc.layers.iter().find(|layer| layer.name == "Bottom").unwrap().id;
    let ctx = h.ctx.clone();
    let (request, _) = ControlRequest::new("ui.menu.invoke", json!({"id": RENAME, "params": {"layer": bottom.0}}));
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(6);
    assert_eq!(h.state().layers_rename, None, "the panel took the request");
    assert!(field_holding(&h, "Bottom").is_some(), "the Bottom field is open");
    h.event(egui::Event::Text("Typed".into()));
    h.run_steps(2);
    invoke_harness(&mut h);
    assert!(field_holding(&h, "Typed").is_some(), "the open editor is not replaced");
    assert!(h.state().session.active().unwrap().selected_layers().is_empty(), "nothing is selected");
    press(&mut h, Key::Escape);
}

#[test]
fn a_name_filter_that_hides_the_top_layer_selects_nothing() {
    let mut app = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    new_layer(&mut app, "Bottom");
    new_layer(&mut app, "Top");
    deselect(&mut app);
    let filter = crate::layer_filter_ui::patched(&Default::default(), &json!({"by": "name", "name": "Bottom"})).unwrap();
    crate::layer_filter_ui::apply(&mut app, filter).unwrap();
    assert!(!enabled(&app), "a top layer the filter hides keeps the entry greyed");
    assert!(invoke_app_result(&mut app, json!({})).is_err(), "the bare route refuses");
    assert!(app.session.active().unwrap().selected_layers().is_empty(), "no layer is selected");
    assert_eq!(app.layers_rename, None, "no editor opens");
}

#[test]
fn a_running_job_greys_the_no_selection_fallback() {
    let mut app = make_app(json!({"width": 32, "height": 24, "background": "white"}));
    new_layer(&mut app, "Bottom");
    new_layer(&mut app, "Top");
    deselect(&mut app);
    assert!(enabled(&app));
    let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let gate = open.clone();
    let work = move |ctx: &photocraft_engine::jobs::JobCtx| {
        while !gate.load(std::sync::atomic::Ordering::Relaxed) {
            ctx.check()?;
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Ok(())
    };
    let started = app.session.start_job("test.hold", json!({}), "Radial Blur", true, work, |_, ()| Ok(json!({}))).unwrap();
    let photocraft_engine::jobs::Started::Job(job) = started else { panic!("the job ran inline") };
    assert!(!enabled(&app), "a job on the document stops the rename");
    assert!(invoke_app_result(&mut app, json!({})).is_err(), "the bare route refuses");
    assert!(app.session.active().unwrap().selected_layers().is_empty(), "no layer is selected");
    assert_eq!(app.layers_rename, None, "no editor opens");
    open.store(true, std::sync::atomic::Ordering::Relaxed);
    app.session.cancel_job(job);
    app.session.join_cancelled_jobs();
}
