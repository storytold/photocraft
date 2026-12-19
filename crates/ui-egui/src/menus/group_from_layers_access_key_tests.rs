//! #18189: English Layer > New > Group from Layers is assigned A without changing translated menus.

use craft::host::target::Os;
use craft::keymap::mnemonic;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;

const GROUP: &str = "layer.new.groupFromLayers";

fn app() -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    let a = app.run("layer.new.layer", json!({"name": "A"}))?["layer"].as_u64().ok_or("new layer A has an id")?;
    app.run("layer.new.layer", json!({"name": "B"}))?;
    app.run("layer.select", json!({"layer": a, "mode": "add"}))?;
    Ok(app)
}

#[test]
fn a_belongs_only_to_group_from_layers_in_the_new_submenu() -> Result<(), String> {
    let app = app()?;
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
    // Remove only this preference: Background's upstream B remains part of the baseline.
    let before_own: Vec<_> = rows.iter().zip(&own).map(|(row, letter)| if row.command.id == GROUP { None } else { *letter }).collect();
    let before = mnemonic::assign_with(&labels, &before_own, &folder);
    for ((row, mark), old) in rows.iter().zip(&marks).zip(&before) {
        // A displaces Artboard to R, which displaces Artboard from Group to the freed F.
        // Keep the complete greedy assignment change explicit; every other sibling stays put.
        let displaced = match row.command.id.as_str() {
            GROUP => Some((('F', Some(6)), ('A', Some(12)))),
            "layer.new.artboard" => Some((('A', Some(0)), ('R', Some(1)))),
            "layer.new.artboardFromGroup" => Some((('R', Some(1)), ('F', Some(9)))),
            _ => None,
        };
        if let Some((previous, current)) = displaced {
            assert_eq!(*old, Some(previous), "{} baseline", row.command.id);
            assert_eq!(*mark, Some(current), "{} assigned letter", row.command.id);
        } else {
            assert_eq!(mark, old, "{} keeps its previous letter", row.command.id);
        }
        if row.command.id == "layer.new.layerFromBackground" {
            assert_eq!(*mark, Some(('B', Some(11))), "Background keeps its upstream priority");
        }
    }
    Ok(())
}

#[test]
fn translated_menus_keep_the_existing_top_level_preferences() {
    for language in ["de", "fr", "tr", "ja"] {
        let preferred = super::mnemonic_letters(language);
        assert_eq!(preferred.len(), crate::menus::TOP_MENUS.len());
        assert!(!preferred.iter().any(|(id, _)| *id == GROUP), "{language} keeps its own group mnemonic");
    }
}

/// The rendered submenu exposes the intended access keys; actual mnemonic dispatch remains unresolved.
#[test]
fn the_rendered_new_submenu_assigns_a_to_group_from_layers() -> Result<(), String> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::from_code("en").ok_or("English is a language")?);
    let app = app()?;
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    let mut h = app_harness(app);
    h.get_by_role_and_label(egui::accesskit::Role::MenuItem, "Layer").click();
    h.run_steps(4);
    h.query_by_label("New").ok_or("Layer contains New")?.click();
    h.run_steps(4);
    let group = h.query_by_label("Group from Layers…").ok_or("New submenu is open")?;
    assert_eq!(group.accesskit_node().data().access_key(), Some("A"));
    let artboard = h.query_by_label("Artboard…").ok_or("Artboard is in the same submenu")?;
    assert_ne!(artboard.accesskit_node().data().access_key(), Some("A"));
    // The measured letters of the submenu's other rows stay.
    for (label, letter) in [("Layer…", "L"), ("Layer from Background…", "B"), ("Group…", "G")] {
        let row = h.query_by_label(label).ok_or_else(|| format!("{label} is in Layer > New"))?;
        assert_eq!(row.accesskit_node().data().access_key(), Some(letter), "{label} keeps its letter");
    }
    Ok(())
}
