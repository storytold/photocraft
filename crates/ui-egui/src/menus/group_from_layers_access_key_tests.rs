//! #18189: English Layer > New > Group from Layers owns A, and the keyboard opens its dialog directly.

use craft::host::target::Os;
use craft::keymap::mnemonic;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};

const GROUP: &str = "layer.new.groupFromLayers";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let a = app.run("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.new.layer", json!({"name": "B"})).unwrap();
    app.run("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    app
}

#[test]
fn a_belongs_only_to_group_from_layers_in_the_new_submenu() {
    let app = app();
    let rows: Vec<_> = crate::menus::menu_rows(&app).into_iter().filter(|row| row.path == ["Layer", "New"] && row.label != "---").collect();
    let labels: Vec<_> = rows.iter().map(|row| row.label.as_str()).collect();
    let preferred = super::mnemonic_letters("en");
    let own: Vec<_> = rows.iter().map(|row| preferred.iter().find(|(id, _)| *id == row.command.id).map(|(_, letter)| *letter)).collect();
    let folder = craft::i18n::Folder::new("en");
    let marks = mnemonic::assign_with(&labels, &own, &folder);
    let a: Vec<_> = rows.iter().zip(&marks).filter(|(_, mark)| mark.is_some_and(|(letter, _)| letter == 'A')).collect();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].0.command.id, GROUP);
    assert_eq!(*a[0].1, Some(('A', Some(12))), "the a in Layers is underlined");
    assert_eq!(a[0].0.label, "Group from Layers…", "the translation key and display text are preserved");
    let before = mnemonic::assign_with(&labels, &vec![None; labels.len()], &folder);
    for ((row, mark), old) in rows.iter().zip(&marks).zip(&before) {
        if row.command.id != GROUP && row.command.id != "layer.new.artboard" {
            assert_eq!(mark, old, "{} keeps its previous letter", row.command.id);
        }
    }
}

#[test]
fn translated_menus_keep_the_existing_top_level_preferences() {
    for language in ["de", "fr", "tr", "ja"] {
        let preferred = super::mnemonic_letters(language);
        assert_eq!(preferred.len(), crate::menus::TOP_MENUS.len());
        assert!(!preferred.iter().any(|(id, _)| *id == GROUP), "{language} keeps its own group mnemonic");
    }
}

#[test]
fn alt_l_n_a_opens_the_group_dialog_and_escape_cancels_it() {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::from_code("en").unwrap());
    for os in [Os::Windows, Os::Linux] {
        let app = app();
        let before: Vec<_> = app.session.active().unwrap().doc.walk().into_iter().map(|(depth, _, layer)| (depth, layer.id, layer.name.clone())).collect();
        let history = app.session.active().unwrap().history.past_len();
        craft::ui::testing::windows::set_os(app.ctx(), os);
        let mut h = app_harness(app);
        tap(&mut h, Key::L, Modifiers::ALT);
        tap(&mut h, Key::N, Modifiers::NONE);
        assert_eq!(h.get_by_label("Group from Layers…").accesskit_node().data().access_key(), Some("A"));
        assert_ne!(h.get_by_label("Artboard…").accesskit_node().data().access_key(), Some("A"));
        tap(&mut h, Key::A, Modifiers::NONE);
        assert!(h.query_by_label("New Group from Layers").is_some(), "{os:?}: A opens the expected dialog immediately");
        assert!(h.state().dialog_open());
        tap(&mut h, Key::Escape, Modifiers::NONE);
        assert!(!h.state().dialog_open(), "{os:?}: Escape closes the dialog");
        let st = h.state().session.active().unwrap();
        let after: Vec<_> = st.doc.walk().into_iter().map(|(depth, _, layer)| (depth, layer.id, layer.name.clone())).collect();
        assert_eq!(after, before, "{os:?}: the layer tree stays as it was");
        assert_eq!(st.history.past_len(), history, "{os:?}: opening and cancelling adds no history step");
    }
}
