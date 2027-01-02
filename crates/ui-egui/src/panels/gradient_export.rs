//! GRD export action shared by the Gradients panel and its row menus.

use craft::behavior::Selection;
use craft::host::PickRequest;
use craft::keymap::CommandRef;
use craft::ui::contract::Entry;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::CommandState;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::{GRADIENTS, PresetKey, PresetUi};
use crate::PhotocraftApp;

pub(super) const COMMAND: &str = "gradient.presets.exportGrd";

pub(super) fn selection(ui: &PresetUi) -> Selection<PresetKey> {
    ui.gradient_selection
        .clone()
        .unwrap_or_else(|| ui.selected.get(GRADIENTS.id).cloned().map(|name| Selection::single(PresetKey::Item(name))).unwrap_or_default())
}

pub(super) fn row_items(enabled: bool) -> Vec<Entry<String>> {
    vec![Entry::new(COMMAND.to_owned(), tl!("Export Selected Gradients…").to_string()).enabled(enabled)]
}

pub(in crate::panels) fn panel_rows(_: &PhotocraftApp) -> Vec<PanelRow> {
    vec![PanelRow::Command(CommandRef::new(COMMAND))]
}

pub(in crate::panels) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let enabled = export_params(app, None).is_some();
    crate::app::framework::derived_states(app, name, &enabled, || vec![(CommandRef::new(COMMAND), CommandState::new().enabled(enabled))])
}

pub(in crate::panels) fn run_fired(app: &mut PhotocraftApp, _: &egui::Context, command: &CommandRef) -> bool {
    if command.id != COMMAND {
        return false;
    }
    run(app, None);
    true
}

pub(super) fn run_context(app: &mut PhotocraftApp, target: &PresetKey) {
    run(app, Some(target));
}

fn export_params(app: &PhotocraftApp, target: Option<&PresetKey>) -> Option<Value> {
    let selected = selection(&app.ui.presets_ui);
    let keys = match target {
        Some(key) if !selected.contains(key) => std::slice::from_ref(key),
        _ => selected.items.as_slice(),
    };
    export_keys(&app.session.presets().gradients, keys)
}

fn export_keys(library: &[photocraft_engine::presets::Group<photocraft_engine::presets::gradients::GradientPreset>], keys: &[PresetKey]) -> Option<Value> {
    let mut presets = Vec::new();
    let mut groups = Vec::new();
    for key in keys {
        match key {
            PresetKey::Item(name) if super::gradient_of_key(library, name).is_some() => presets.push(super::gradient_path(name)),
            PresetKey::Group(name) => match super::panel_group_parts(GRADIENTS, name) {
                (subgroup, Some(parent)) => {
                    if library.iter().any(|group| group.name == parent && group.subgroups.iter().any(|sub| sub.name == subgroup && sub.item_count() > 0)) {
                        groups.push(json!([parent, subgroup]));
                    }
                }
                (name, None) => {
                    if library.iter().any(|group| group.name == name && group.item_count() > 0) {
                        groups.push(json!(name));
                    }
                }
            },
            PresetKey::GradientFolder(path) => {
                if let Some((root, folder)) = path.split_first() {
                    let root = super::panel_group_parts(GRADIENTS, root).0;
                    let exists = library.iter().any(|group| group.name == root && group.items.iter().any(|preset| preset.folder.starts_with(folder)));
                    if exists {
                        let mut path = path.clone();
                        path[0] = root;
                        groups.push(json!(path));
                    }
                }
            }
            _ => {}
        }
    }
    (!presets.is_empty() || !groups.is_empty()).then(|| json!({"presets": presets, "groups": groups}))
}

fn run(app: &mut PhotocraftApp, target: Option<&PresetKey>) {
    if let Some(params) = export_params(app, target)
        && let Err(error) = save(app, params)
    {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// Automation uses the explicit export command with its workspace decision, never the ambient picker writer.
fn require_interactive_save(app: &PhotocraftApp) -> Result<(), String> {
    if app.automation_input || app.session.authorize.is_some() {
        return Err(tl!("Use the gradient export command with an automation workspace destination.").to_string());
    }
    Ok(())
}

fn save(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    require_interactive_save(app)?;
    let exported = app.run(COMMAND, params)?;
    let bytes = exported["data"]
        .as_str()
        .and_then(photocraft_engine::paint::tile::b64_decode)
        .ok_or_else(|| tl!("The exported gradient data could not be read.").to_string())?;
    app.ask_file(save_request(), move |app, picked| {
        require_interactive_save(app)?;
        let path = crate::file_dialog::path_strings(&picked).into_iter().next().ok_or_else(|| tl!("Choose a gradient file to save.").to_string())?;
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        let count = exported["count"].as_u64().unwrap_or_default();
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(
            &crate::i18n::trn(crate::i18n::current(), count, "Exported {n} gradient to {file}", "Exported {n} gradients to {file}"),
            &[("file", &crate::file_open::display_name(&path))],
        );
        Ok(json!({"path": path, "count": count}))
    })
}

fn save_request() -> PickRequest {
    PickRequest::save("gradients").file_name(tl!("Untitled Gradients.GRD")).suggested_extension("grd").filter(tl!("Gradients (*.GRD)"), &["grd"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_engine::presets::{Group, gradients::GradientPreset};

    #[test]
    fn panel_and_row_actions_use_selected_gradients_and_exact_folder_paths() {
        let preset = |name: &str, folder: &[&str]| {
            let mut p = GradientPreset::new(name, &["000000", "ffffff"]);
            p.folder = folder.iter().map(|part| (*part).to_owned()).collect();
            p
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.presets_mut().gradients = vec![
            Group::new("Imported", vec![preset("Warm", &["A", "B"]), preset("Cool", &["Other"])]),
            Group::new("Basics", vec![preset("Black", &[])]),
            Group::new("Empty", vec![]),
        ];
        let folder = PresetKey::GradientFolder(vec!["Imported".into(), "A".into()]);
        let item = PresetKey::Item("Black".into());
        let unselected = PresetKey::Item("Cool".into());
        assert!(export_params(&app, None).is_none());
        assert!(export_params(&app, Some(&PresetKey::Group("Empty".into()))).is_none());
        app.ui.presets_ui.gradient_selection = Some(Selection::new(vec![folder.clone(), item.clone()], Some(item), Some(folder.clone())));
        let expected = json!({"groups": [["Imported", "A"]], "presets": [["Black"]]});
        assert_eq!(export_params(&app, None), Some(expected.clone()));
        assert_eq!(export_params(&app, Some(&folder)), Some(expected));
        assert_eq!(export_params(&app, Some(&unselected)), Some(json!({"groups": [], "presets": [["Cool"]]})));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_automation_input_cannot_open_the_ambient_export_picker() {
        let files = std::sync::Arc::new(craft::host::ScriptedFiles::held());
        let services = crate::Services { files: Some(files.clone()), ..Default::default() };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.automation_input = true;

        let error = save(&mut app, json!({"groups": ["Basics"]})).unwrap_err();
        assert!(error.contains("automation workspace"));
        assert!(files.requests().is_empty());
        assert!(!app.file_dialog_open());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn panel_and_context_saves_write_their_selection_without_changing_history() {
        use craft::host::{Picked, ScriptedFiles};
        use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

        let files = Arc::new(ScriptedFiles::held());
        let written = Rc::new(RefCell::new(Vec::<(String, Vec<u8>)>::new()));
        let log = written.clone();
        let services = crate::Services {
            files: Some(files.clone()),
            write: Some(Box::new(move |path, bytes| {
                log.borrow_mut().push((path.to_owned(), bytes.to_vec()));
                Ok(())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        let before = app.session.active().unwrap().history.past_len();

        let mut nested = GradientPreset::new("Inside", &["000000", "ffffff"]);
        nested.folder = vec!["Nested".into()];
        let root = GradientPreset::new("Outside", &["000000", "ff0000"]);
        app.session.presets_mut().gradients = vec![Group::new("Imported", vec![nested, root])];
        let folder = PresetKey::GradientFolder(vec!["Imported".into(), "Nested".into()]);
        app.ui.presets_ui.gradient_selection = Some(Selection::single(folder));

        let ctx = app.ctx().clone();
        assert!(run_fired(&mut app, &ctx, &CommandRef::new(COMMAND)));
        assert_eq!(files.requests().last(), Some(&save_request()));
        files.answer(Picked::Paths(vec![PathBuf::from("folder.grd")])).unwrap();
        app.poll_file_dialog();

        run_context(&mut app, &PresetKey::Item("Outside".into()));
        assert_eq!(files.requests().last(), Some(&save_request()));
        files.answer(Picked::Paths(vec![PathBuf::from("item.grd")])).unwrap();
        app.poll_file_dialog();

        run_context(&mut app, &PresetKey::Item("Outside".into()));
        files.answer(Picked::Paths(vec![PathBuf::from("declined.grd")])).unwrap();
        app.automation_input = true;
        app.poll_file_dialog();
        app.automation_input = false;
        assert!(app.ui.status_error);

        let written = written.borrow();
        assert_eq!(written.len(), 2);
        for ((path, bytes), (expected_file, expected_name, expected_folder)) in
            written.iter().zip([("folder.grd", "Inside", vec!["Imported", "Nested"]), ("item.grd", "Outside", vec!["Imported"])])
        {
            assert_eq!(path, expected_file);
            let exported = craft_psd::grd::parse_with_folders(bytes).unwrap();
            assert_eq!(exported.gradients.len(), 1);
            assert_eq!(exported.gradients[0].name, expected_name);
            assert_eq!(exported.folders, [expected_folder]);
        }
        assert_eq!(app.session.active().unwrap().history.past_len(), before);
    }

    #[test]
    fn export_picker_offers_only_grd_with_the_default_gradients_name() {
        let request = save_request();
        assert_eq!(request.kind, craft::host::PickKind::Save);
        assert_eq!(request.purpose, "gradients");
        assert_eq!(request.file_name.as_deref(), Some("Untitled Gradients.GRD"));
        assert_eq!(request.filters.len(), 1);
        assert_eq!(request.filters[0].extensions, ["grd"]);
    }

    #[test]
    fn export_distinguishes_literal_separator_names_from_subgroup_rows() {
        let literal = "A\u{1f}B\u{1f}C";
        let preset = |name| GradientPreset::new(name, &["000000", "ffffff"]);
        let mut group = Group::new("A", vec![preset(literal)]);
        group.subgroups.push(Group::new("B", vec![preset("C")]));
        let keys = [PresetKey::Item(super::super::gradient_component(literal)), PresetKey::Item("A\u{1f}B\u{1f}C".into())];
        assert_eq!(export_keys(&[group], &keys).unwrap()["presets"], json!([[literal], ["A", "B", "C"]]));
    }

    #[test]
    fn exporting_a_legacy_subgroup_row_targets_the_subgroup_not_a_top_level_group_with_the_same_name() {
        let preset = |name: &str| GradientPreset::new(name, &["000000", "ffffff"]);
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut legacy = Group::new("Legacy Gradients", Vec::new());
        legacy.subgroups.push(Group::new("Pastels", vec![preset("LegacyPastel")]));
        legacy.subgroups.push(Group::new("EmptySub", Vec::new()));
        app.session.presets_mut().gradients = vec![Group::new("Pastels", vec![preset("TopPastel")]), legacy];

        let subgroup_key = PresetKey::Group(format!("Legacy Gradients{}Pastels", super::super::SUBGROUP_SEP));
        let empty_subgroup_key = PresetKey::Group(format!("Legacy Gradients{}EmptySub", super::super::SUBGROUP_SEP));
        let parent_key = PresetKey::Group("Legacy Gradients".into());

        assert!(export_params(&app, Some(&empty_subgroup_key)).is_none());
        assert_eq!(export_params(&app, Some(&parent_key)), Some(json!({"groups": ["Legacy Gradients"], "presets": []})));

        let params = export_params(&app, Some(&subgroup_key)).expect("non-empty subgroup should export");
        assert_eq!(params, json!({"groups": [["Legacy Gradients", "Pastels"]], "presets": []}));

        let exported = app.run(COMMAND, params).unwrap();
        let bytes = photocraft_engine::paint::tile::b64_decode(exported["data"].as_str().unwrap()).unwrap();
        let parsed = craft_psd::grd::parse_with_folders(&bytes).unwrap();
        let names: Vec<_> = parsed.gradients.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["LegacyPastel"]);
        assert_eq!(parsed.folders, [vec!["Legacy Gradients", "Pastels"]]);
    }
}
