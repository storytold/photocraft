//! #10884: Select › Find Layers opens the Layers panel's Name filter, against the cases measured in
//! Photoshop.

use craft::layers::ui::filter::FilterBy;
use photocraft_doc::LayerId;
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::json;

use crate::PhotocraftApp;

/// "LinkA", "Other" and "LinkB" over the Background, "Other" selected.
fn session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    for name in ["LinkA", "Other", "LinkB"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    s.execute("layer.select", json!({"name": "Other"})).unwrap();
    s
}

/// The app on [`session`], without its window.
fn fixture() -> Box<PhotocraftApp> {
    PhotocraftApp::new(session(), crate::Services::default())
}

fn id(app: &PhotocraftApp, name: &str) -> LayerId {
    app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id).unwrap_or_else(|| panic!("no layer {name}"))
}

fn selected(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().selected_layers().to_vec()
}

/// The names the panel's filter lists, top to bottom.
fn listed(app: &PhotocraftApp) -> Vec<String> {
    super::tests::listed_app(app)
}

fn find(app: &mut PhotocraftApp, params: serde_json::Value) -> serde_json::Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "select.findLayers", params).unwrap()
}

#[test]
fn a_name_param_sets_the_filter_text_without_changing_the_selection() {
    let mut app = fixture();
    let link_a = id(&app, "LinkA");
    app.session.execute("layer.select", json!({"layer": link_a.0})).unwrap();
    let reply = find(&mut app, json!({"name": "link"}));
    assert_eq!((app.ui.layer_filter.by, app.ui.layer_filter.name.as_str()), (FilterBy::Name, "link"));
    assert_eq!(reply["selected"], json!([id(&app, "LinkA").0, id(&app, "LinkB").0]), "the reply lists the matching layers");
    assert_eq!(listed(&app), ["LinkB", "LinkA"]);
    assert_eq!(selected(&app), [link_a], "LinkA stays selected; LinkB, also listed, isn't selected");
    assert!(!app.find_layers_focus, "a script does not take the keyboard focus");
}

/// #27829: the spaces around the Name text count, in the panel and in the reply; only spaces filter nothing.
#[test]
fn spaces_around_the_name_text_count() {
    let mut app = fixture();
    app.run("layer.new.layer", json!({"name": "Inside Pixel"})).unwrap();
    let every = ["LinkB", "Inside Pixel", "Other", "LinkA", "Background"];
    for (name, matching) in [("link ", &[][..]), (" link", &[]), ("inside ", &["Inside Pixel"]), (" ", &every)] {
        let reply = find(&mut app, json!({"name": name}));
        assert_eq!(listed(&app), matching, "{name:?} in the panel");
        let mut ids: Vec<u64> = matching.iter().map(|layer| id(&app, layer).0).collect();
        ids.reverse();
        assert_eq!(reply["selected"], json!(ids), "{name:?} in the reply");
    }
}

#[test]
fn a_hidden_filter_row_stays_hidden_and_does_not_take_the_focus_later() {
    // Measured in Photoshop: with Filter Options › Hide, Find Layers switches to Name but leaves
    // the row hidden, and showing the row afterwards does not put the caret in the field.
    let mut h = crate::layers_panel_nodes::panel_harness(session());
    h.state_mut().ui.layers_settings.show_filters = false;
    h.state_mut().ui.layer_filter.name = "lin".into();
    h.run_steps(4);
    find(h.state_mut(), json!({}));
    h.run_steps(4);
    assert_eq!(h.state().ui.layer_filter.by, FilterBy::Name);
    assert!(!h.state().ui.layers_settings.show_filters, "the filter row stays hidden");
    h.state_mut().ui.layers_settings.show_filters = true;
    h.run_steps(4);
    assert!(h.ctx.memory(|m| m.focused()).is_none(), "showing the row later does not focus the Name field");
    assert_eq!(h.state().ui.layer_filter.name, "lin");
    find(h.state_mut(), json!({"name": "link"}));
    h.run_steps(4);
    assert!(h.ctx.memory(|m| m.focused()).is_none(), "a script's name does not focus the field either");
}

#[test]
fn engine_execute_without_a_name_lists_what_the_panel_lists() {
    let mut app = fixture();
    app.run("select.findLayers", json!({"name": "link"})).unwrap();
    app.ui.layer_filter.by = FilterBy::Kind;
    let reply = app.run("select.findLayers", json!({})).unwrap();
    assert_eq!(app.ui.layer_filter.name, "link", "the Name text is kept");
    assert_eq!(reply["selected"], json!([id(&app, "LinkA").0, id(&app, "LinkB").0]), "the reply lists the layers the kept text matches");
    assert_eq!(reply["layerFilter"], json!({"by": "name", "name": "link"}));
    assert_eq!(listed(&app), ["LinkB", "LinkA"]);
}

#[test]
fn an_action_step_sets_the_panel_filter_as_the_menu_command_does() {
    // #13157: playback ran the step in the engine only, so the panel kept its filter and the
    // hidden "Other" stayed selected.
    let mut app = fixture();
    app.ui.layer_filter.by = FilterBy::Kind;
    let step = photocraft_engine::actions_cmds::ActionStep::new("select.findLayers", json!({"name": "link"}));
    app.session.actions_mut().list.push(photocraft_engine::actions_cmds::Action::new("Find", vec![step])).unwrap();
    let played = app.run("actions.play", json!({"action": "Find"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!((app.ui.layer_filter.by, app.ui.layer_filter.name.as_str()), (FilterBy::Name, "link"));
    assert_eq!(listed(&app), ["LinkB", "LinkA"]);
    assert_eq!(selected(&app), [], "the filter hides \"Other\", which is deselected");
}
