//! #31818: Select › Save Selection has a Document list that ends with New. With New chosen, Channel lists only New,
//! and OK puts the selection into a new Multichannel document.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use photocraft_color::ColorMode;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const SAVE: &str = "select.saveSelection";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 32×32 document with a pixel layer "Layer 1" above the Background, an alpha channel "Keep" and a 10×10 selection.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run(SAVE, json!({"name": "Keep"})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    app.sync_views();
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, SAVE, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    dialog
}

fn field(h: &H, dialog: DialogId, key: &str) -> Option<Value> {
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog)?;
    serde_json::to_value(form.fields()).ok()?.get(key).cloned()
}

fn set(h: &mut H, dialog: DialogId, key: &str, value: &str) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let reply = h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, key, json!(value)).map_err(|e| format!("{e:?}"));
    h.run_steps(4);
    reply
}

fn confirm(h: &mut H, dialog: DialogId) {
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(3);
}

/// Opens the dropdown labelled `label` and returns its entries from top to bottom: `―` where a separator sits, and
/// a greyed entry in brackets.
fn list(h: &mut H, label: &str) -> Vec<String> {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("a {label} dropdown"))
        .click();
    h.run_steps(3);
    let mut entries: Vec<(f32, String)> = h
        .query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| {
            let node = n.accesskit_node();
            let text = match (node.role() == Role::ListBoxOption, node.label().unwrap_or_default()) {
                (false, _) => "―".to_owned(),
                (true, label) if node.is_disabled() => format!("[{label}]"),
                (true, label) => label,
            };
            (n.rect().min.y, text)
        })
        .collect();
    entries.sort_by(|a, b| a.0.total_cmp(&b.0));
    entries.into_iter().map(|(_, text)| text).collect()
}

#[test]
fn document_lists_the_active_image_then_new() {
    let mut h = harness();
    let dialog = open(&mut h);
    let name = h.state().session.active().unwrap().doc.name.clone();
    assert_eq!(field(&h, dialog, "document"), Some(json!("active")), "the image itself is preselected");
    assert_eq!(list(&mut h, "Document"), [name.as_str(), "New"]);
}

#[test]
fn choosing_new_leaves_only_new_in_channel_and_no_mask_entry() {
    let mut h = harness();
    let dialog = open(&mut h);
    set(&mut h, dialog, "channel", "Keep").unwrap();
    set(&mut h, dialog, "operation", "add").unwrap();
    set(&mut h, dialog, "document", "new").unwrap();
    assert_eq!(field(&h, dialog, "channel"), Some(json!("new")));
    assert_eq!(field(&h, dialog, "operation"), Some(json!("new")));
    assert_eq!(list(&mut h, "Channel"), ["New"]);

    let mut h = harness();
    let dialog = open(&mut h);
    set(&mut h, dialog, "document", "new").unwrap();
    assert_eq!(list(&mut h, "Operation"), ["New", "[Replace]", "[Add]", "[Subtract]", "[Intersect]"]);
    assert!(set(&mut h, dialog, "channel", "Keep").is_err() || field(&h, dialog, "channel") == Some(json!("new")), "no other channel can be chosen");
}

/// Back on the image itself, the Channel list is the whole one again.
#[test]
fn choosing_the_image_again_brings_its_channels_back() {
    let mut h = harness();
    let dialog = open(&mut h);
    set(&mut h, dialog, "document", "new").unwrap();
    set(&mut h, dialog, "document", "active").unwrap();
    assert_eq!(list(&mut h, "Channel"), ["Layer 1 Mask", "―", "Keep", "New"]);
}

#[test]
fn ok_with_new_makes_the_document() {
    for (typed, want) in [(None, "Alpha 1"), (Some("Sky"), "Sky")] {
        let mut h = harness();
        let before = h.state().session.documents()[0].history.entries();
        let dialog = open(&mut h);
        set(&mut h, dialog, "document", "new").unwrap();
        if let Some(name) = typed {
            set(&mut h, dialog, "name", name).unwrap();
        }
        confirm(&mut h, dialog);
        let session = &h.state().session;
        assert_eq!((session.documents().len(), session.active_index()), (2, Some(1)), "{typed:?}: the new document is the active one");
        let made = &session.documents()[1];
        assert_eq!(made.doc.mode, ColorMode::Multichannel, "{typed:?}");
        assert_eq!(made.doc.size, session.documents()[0].doc.size, "{typed:?}");
        assert_eq!(made.doc.channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), [want], "{typed:?}");
        assert_eq!(made.history.entries(), ["Save Selection"], "{typed:?}");
        let source = &session.documents()[0];
        assert_eq!(source.doc.channels.len(), 1, "{typed:?}: the source gets no channel");
        assert!(source.doc.selection.is_some(), "{typed:?}: the source keeps its selection");
        assert_eq!(source.history.entries(), before, "{typed:?}: the source gets no history step");
    }
}

/// A save into the image itself sends no `document`, so its step is the one it was before the list was added.
#[test]
fn ok_on_the_image_itself_saves_into_it() {
    let mut h = harness();
    let dialog = open(&mut h);
    set(&mut h, dialog, "name", "Sky").unwrap();
    confirm(&mut h, dialog);
    let session = &h.state().session;
    assert_eq!(session.documents().len(), 1);
    assert_eq!(session.documents()[0].doc.channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Keep", "Sky"]);
}

#[test]
fn the_command_gets_document_only_for_a_new_one() {
    let params = |fields: Value| {
        let Value::Object(mut map) = fields else { panic!("an object") };
        crate::menus::view_cmds::dialogs::save_selection_params(&mut map);
        Value::Object(map)
    };
    let hidden = json!({});
    assert_eq!(
        params(json!({"document": "active", "channel": "new", "operation": "new", "__maskEntry": "unmasked", "__destinationSelectors": hidden})),
        json!({"channel": "new", "operation": "new"})
    );
    assert_eq!(
        params(json!({"document": "new", "channel": "new", "operation": "new", "__maskEntry": "none", "__destinationSelectors": hidden})),
        json!({"document": "new", "channel": "new", "operation": "new"})
    );
    assert_eq!(params(json!({"channel": "mask", "operation": "add", "__maskEntry": "masked"})), json!({"channel": "mask", "operation": "add"}));
}
