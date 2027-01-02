use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::registry;

fn with_mask() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 2, "width": 8, "height": 8})).unwrap();
    app.run("layer.layerMask.revealSelection", json!({})).unwrap();
    app.ui.mask_target = true;
    app
}

#[test]
fn properties_lists_and_enables_only_the_targeted_pixel_mask_commands() {
    let mut app = with_mask();
    let panel = registry::entry("properties").unwrap();
    let rows = (panel.rows)(&app);
    let ids: Vec<_> = rows
        .iter()
        .map(|row| match row {
            PanelRow::Command(command) => Some(command.id.as_str()),
            PanelRow::Separator => None,
            _ => panic!("unexpected Properties row"),
        })
        .collect();
    assert_eq!(
        ids,
        [
            Some("layersPanel:maskOptions"),
            None,
            Some("layersPanel:loadMask:add"),
            Some("layersPanel:loadMask:subtract"),
            Some("layersPanel:loadMask:intersect"),
        ],
    );
    let states = (panel.states)(&app, panel.id);
    for ((command, state), label) in
        states.iter().zip(["Mask Options…", "Add Mask To Selection", "Subtract Mask From Selection", "Intersect Mask With Selection"])
    {
        assert!(ids.contains(&Some(command.id.as_str())));
        assert_eq!(*state, CommandState::new().title(label));
    }
    assert_eq!(states.len(), 7);
    for (command, state) in states.iter().skip(4) {
        assert!(command.id.starts_with("propertiesPanel:loadVectorMask:") && !state.is_enabled(), "the vector mask entries are greyed");
    }

    app.ui.vector_mask_target = true;
    assert!((panel.rows)(&app).is_empty(), "the vector mask keeps the ordinary dock menu");
    app.ui.vector_mask_target = false;
    app.ui.mask_target = false;
    assert!((panel.rows)(&app).is_empty(), "layer contents keep the ordinary dock menu");
}

#[test]
fn properties_mask_options_opens_the_existing_layer_mask_dialog() {
    let mut app = with_mask();
    let ctx = app.ctx().clone();
    assert!(registry::run_fired(&mut app, &ctx, &CommandRef::new("layersPanel:maskOptions")));
    assert_eq!(crate::dialogs::params::captured(&app, "channel.options")["channel"], json!("mask"));
}

#[test]
fn properties_mask_labels_reuse_catalog_translations_and_keep_title_case_fallbacks() {
    let german = crate::i18n::fixture_lang("de", "\tAdd Mask To Selection\tTitle-case catalog\n\tAdd Mask to Selection\tSentence-case catalog\n");
    let label = |language, title_case: &'static str, sentence_case: &'static str| {
        super::mask_load_label(language, title_case, crate::i18n::tr(language, title_case), sentence_case)
    };
    assert_eq!(label(german, "Add Mask To Selection", "Add Mask to Selection"), "Title-case catalog");
    let german = crate::i18n::fixture_lang("de", "\tAdd Mask to Selection\tMaske zur Auswahl hinzufügen\n");
    assert_eq!(label(german, "Add Mask To Selection", "Add Mask to Selection"), "Maske zur Auswahl hinzufügen");
    assert_eq!(label(german, "Subtract Mask From Selection", "Subtract Mask from Selection"), "Subtract Mask From Selection");
    assert_eq!(label(crate::i18n::Lang::EN, "Add Mask To Selection", "Add Mask to Selection"), "Add Mask To Selection");
}

#[test]
fn properties_command_states_use_translated_mask_labels_for_the_active_locale() {
    let german = crate::i18n::fixture_lang("de", "\tAdd Mask to Selection\tMaske zur Auswahl hinzufügen\n");
    let app = with_mask();
    crate::i18n::with_language(german, || {
        let panel = registry::entry("properties").unwrap();
        let states = (panel.states)(&app, panel.id);
        let (_, state) = states.iter().find(|(command, _)| command.id == "layersPanel:loadMask:add").unwrap();
        assert_eq!(*state, CommandState::new().title("Maske zur Auswahl hinzufügen"));
    });
}

#[test]
fn properties_mask_selection_rows_use_the_existing_channel_operations() {
    for (operation, expected) in [("add", [true, true, true]), ("subtract", [false, false, true]), ("intersect", [false, true, false])] {
        let mut app = with_mask();
        app.run("select.rect", json!({"x": 8, "y": 2, "width": 8, "height": 8})).unwrap();
        let ctx = app.ctx().clone();
        let command = CommandRef::new(format!("layersPanel:loadMask:{operation}"));
        assert!(registry::run_fired(&mut app, &ctx, &command));
        let doc = &app.session.active().unwrap().doc;
        let selection = doc.selection.as_ref().unwrap();
        assert_eq!([5, 9, 13].map(|x| selection.pixel(x, 5)[0] > 0.5), expected, "{operation}");
    }
}
