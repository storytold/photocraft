use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use serde_json::{Value, json};

use super::channel_form;
use crate::PhotocraftApp;

const CALC: &str = "image.calculations";

fn run(app: &mut PhotocraftApp, command: &str, params: Value) -> Value {
    app.run(command, params).unwrap_or_else(|error| panic!("{command}: {error}"))
}

fn documents() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    run(&mut app, "file.new", json!({"width": 8, "height": 6, "name": "other"}));
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "mode": "gray", "name": "gray", "background": "#808080"}));
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "depth": 16, "name": "rgb16"}));
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "name": "source", "background": "#409080"}));
    run(&mut app, "layer.new.layer", json!({"name": "S1"}));
    run(&mut app, "edit.fill", json!({"color": "#006000"}));
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "name": "target", "background": "#80c864"}));
    run(&mut app, "layer.new.layer", json!({"name": "Top"}));
    run(&mut app, "layer.new.layer", json!({"name": "Masked"}));
    run(&mut app, "layer.layerMask.revealAll", json!({}));
    run(&mut app, "layer.select", json!({"name": "Background"}));
    app.sync_views();
    app
}

fn labels<'a>(params: &'a [Param], key: &str) -> Vec<&'a str> {
    let row = params.iter().find(|row| row.key == key).unwrap();
    let ParamKind::Choice { options, .. } = &row.kind else { panic!("{key} is a choice") };
    options.iter().map(|(_, label)| label.as_str()).collect()
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, CALC, json!({})).unwrap();
    crate::dialogs::testing::show(app);
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .map(|dialog| dialog.id)
        .find(|id| Some(id.value().to_string().as_str()) == reply["dialog"].as_str())
        .unwrap()
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value)
}

fn fields(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.id == id).unwrap().fields.unwrap()
}

#[test]
fn documents_follow_opening_order_and_layers_follow_stack_order() {
    let mut app = documents();
    let ty = run(&mut app, "type.create", json!({"size": 10, "x": 2, "y": 12, "text": "Lettering"}));
    run(&mut app, "layer.select", json!({"name": "Background"}));
    let background = app.session.active().unwrap().active_layer.unwrap().0;
    let title = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(ty["layer"].as_u64().unwrap())).unwrap().name.clone();

    // Moving a tab changes workspace indices, while the lists stay in opening order.
    app.session.move_document(4, 0).unwrap();
    let (params, initial) = channel_form(&app, CALC).unwrap();
    for key in ["source1Document", "source2Document"] {
        assert_eq!(labels(&params, key), ["gray", "source", "target"]);
        assert_eq!(initial.text(key), Some("0"));
    }
    for key in ["source1Layer", "source2Layer"] {
        let layer_labels = labels(&params, key);
        assert_eq!(layer_labels.first(), Some(&"Merged"));
        assert!(layer_labels.contains(&title.as_str()), "type layers appear in the picker");
        assert_eq!(layer_labels.into_iter().filter(|name| *name != title).collect::<Vec<_>>(), ["Merged", "Masked", "Top", "Background"]);
    }
    assert_eq!(initial.text("source1Layer"), Some("merged"));
    assert_eq!(initial.text("source2Layer"), Some(background.to_string().as_str()));
}

#[test]
fn either_document_picker_refreshes_its_own_layer_and_channel() {
    let mut app = documents();
    let id = open(&mut app);
    let before = fields(&app, id);

    set(&mut app, id, "source1Document", json!("1")).unwrap();
    assert!(set(&mut app, id, "source1Layer", json!("merged")).is_err(), "one layer leaves no Merged choice");
    assert!(set(&mut app, id, "source1Channel", json!("Red")).is_err(), "Red is unavailable in grayscale");
    let changed = fields(&app, id);
    assert_eq!(changed["source1Layer"], app.session.documents()[1].doc.layers[0].id.0.to_string());
    assert_eq!(changed["source1Channel"], "Gray");
    for key in ["source2Document", "source2Layer", "source2Channel"] {
        assert_eq!(changed[key], before[key], "{key} stays independent");
    }

    let source = &app.session.documents()[3].doc;
    let layer = source.layers.last().unwrap().id.0.to_string();
    set(&mut app, id, "source2Document", json!("3")).unwrap();
    set(&mut app, id, "source2Layer", json!(layer)).unwrap();
    set(&mut app, id, "source2Channel", json!("Green")).unwrap();
    let changed = fields(&app, id);
    assert_eq!(changed["source2Layer"], layer);
    assert_eq!(changed["source2Channel"], "Green");
    assert_eq!(changed["source1Channel"], "Gray");
}

#[test]
fn cross_document_preview_and_ok_compute_the_same_plane_as_the_command() {
    let mut app = documents();
    let id = open(&mut app);
    let ctx = app.ctx().clone();
    let preview = |app: &mut PhotocraftApp| {
        crate::canvas::ensure_filter_preview(app, 4, &ctx).expect("the selected sources preview on the target");
        let doc = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
        photocraft_compose::flatten(doc).px.iter().map(|pixel| pixel[0]).collect::<Vec<_>>()
    };
    let before = preview(&mut app);
    let gray = app.session.documents()[1].doc.layers[0].id.0;
    let s1 = app.session.documents()[3].doc.layers.last().unwrap().id.0;
    for (key, value) in [
        ("source1Document", json!("1")),
        ("source2Document", json!("3")),
        ("source2Layer", json!(s1.to_string())),
        ("source2Channel", json!("Green")),
        ("source2Invert", json!(true)),
    ] {
        set(&mut app, id, key, value).unwrap();
    }
    let shown = preview(&mut app);
    assert_ne!(shown, before, "changing the source changes the canvas preview");

    crate::dialogs::confirm(&mut app, &ctx, id).expect("OK accepts both source specifications");
    let via_dialog = app.session.active().unwrap().doc.channels.last().unwrap().surface.read_region(app.session.active().unwrap().doc.bounds());
    run(
        &mut app,
        CALC,
        json!({
            "source1": {"document": 1, "layer": gray, "channel": "Gray", "invert": false},
            "source2": {"document": 3, "layer": s1, "channel": "Green", "invert": true},
            "blending": "multiply",
            "result": "newChannel",
        }),
    );
    let doc = &app.session.active().unwrap().doc;
    let direct = doc.channels.last().unwrap().surface.read_region(doc.bounds());
    assert_eq!(via_dialog, direct);
    assert_eq!(shown.len(), direct.len());
    assert!(shown.iter().zip(&direct).all(|(shown, direct)| (shown - direct).abs() <= 1.0 / 255.0));
}

#[test]
fn accessible_source_dropdowns_expose_the_options_and_accept_keyboard_selection() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let app = documents();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx.clone()).with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |_| app);
    h.run_steps(3);
    crate::menus::invoke(h.state_mut(), &ctx, CALC, json!({})).unwrap();
    h.run_steps(4);

    let combo = |h: &Harness<'static, Box<PhotocraftApp>>, label: &str| h.get_by_role_and_label(Role::ComboBox, label).value().unwrap_or_default();
    assert_eq!(combo(&h, "Source 1"), "target");
    assert_eq!(combo(&h, "Source 2"), "target");
    h.get_by_role_and_label(Role::ComboBox, "Source 1").click();
    h.run_steps(2);
    let names: Vec<_> = h.query_all_by_role(Role::ListBoxOption).filter_map(|option| option.accesskit_node().label()).collect();
    assert_eq!(names, ["gray", "source", "target"]);
    h.key_press(egui::Key::Home);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);

    assert_eq!(combo(&h, "Source 1"), "gray");
    assert_eq!(combo(&h, "Source 1 Layer"), "Background");
    assert_eq!(combo(&h, "Source 1 Channel"), "Gray");
    assert_eq!(combo(&h, "Source 2"), "target");
    assert!(h.get_by_role_and_label(Role::ComboBox, "Source 1").is_focused());
}
