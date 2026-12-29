//! RAW Defaults: starting adjustments and camera matching, separate from the output workflow.

use std::collections::{BTreeMap, BTreeSet};

use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::form::Field;
use craft::ui::patterns::preferences::SettingsDraft;
use craft::ui::pickers::Select;
use photocraft_engine::prefs::{RawCameraDefault, RawDefaults, RawDevelopPreset, RawOpeningDefault};
use photocraft_io::raw::CameraModel;

use crate::PhotocraftApp;

pub(in super::super) const GLOBAL: &str = "rawDefaults.openingDefault";
pub(in super::super) const OVERRIDE: &str = "rawDefaults.overrideOpeningByCamera";
pub(in super::super) const CAMERAS: &str = "rawDefaults.cameraOpeningDefaults";
pub(in super::super) const PRESETS: &str = "rawDefaults.developPresets";

pub(in super::super) type Cameras = BTreeMap<CameraModel, BTreeSet<String>>;

/// Cameras of raws being reviewed or already open as documents. Serial numbers are display-only.
pub(in super::super) fn cameras(app: &PhotocraftApp) -> Cameras {
    let shown = app.raw.as_ref().and_then(|raw| raw.raw_open.as_ref()).map(|raw| raw.document);
    let is_raw_name = |name: &str| name.rsplit_once('.').is_some_and(|(_, ext)| photocraft_io::raw::EXTENSIONS.iter().any(|raw| ext.eq_ignore_ascii_case(raw)));
    let mut cameras = Cameras::new();
    for state in app.session.documents() {
        if Some(state.doc.id) != shown
            && !app.raw_shelf.iter().any(|held| held.raw.document == state.doc.id)
            && !is_raw_name(state.path.as_deref().unwrap_or(&state.doc.name))
        {
            continue;
        }
        let Some(exif) = state.doc.metadata.exif.as_deref() else { continue };
        let Some(model) = CameraModel::from_exif(exif) else { continue };
        let serials = cameras.entry(model).or_default();
        // EXIF BodySerialNumber and DNG CameraSerialNumber. Neither is persisted in an override.
        if let Some(tag) = photocraft_algo::exif::file_tag_rows(exif).into_iter().find(|row| matches!(row.tag, 0xa431 | 0xc62f)) {
            let serial = tag.value.trim();
            if !serial.is_empty() {
                serials.insert(serial.chars().take(128).collect());
            }
        }
    }
    cameras
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum CameraChoice {
    #[default]
    Global,
    Specific(RawOpeningDefault),
}

#[derive(Clone, Default)]
struct CameraControls {
    selected: Option<CameraModel>,
    serials: bool,
    choice: CameraChoice,
    saved_choice: CameraChoice,
}

impl CameraControls {
    fn refresh(&mut self, overrides: &[RawCameraDefault]) {
        let saved = current_choice(overrides, self.selected.as_ref());
        if saved != self.saved_choice {
            self.choice = saved.clone();
            self.saved_choice = saved;
        }
    }
}

fn controls_id() -> egui::Id {
    egui::Id::unique("raw_opening_defaults_camera_controls")
}

fn import_id() -> egui::Id {
    egui::Id::unique("raw_opening_defaults_import_preset")
}

pub(in super::super) fn forget_controls(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<CameraControls>(controls_id()));
}

pub(in super::super) fn take_import_request(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| data.remove_temp::<bool>(import_id())).unwrap_or(false)
}

pub(in super::super) fn parse_preset(path: &str, bytes: &[u8]) -> Result<RawDevelopPreset, String> {
    let name = crate::file_open::display_name(path);
    let name = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem).trim().to_string();
    if name.is_empty() {
        return Err(tl!("A RAW Develop preset needs a name.").into());
    }
    let mut settings = photocraft_algo::camera_raw::CameraRaw::default();
    let report = photocraft_io::camera_raw_xmp::load(&mut settings, bytes)?;
    if report.applied == 0 || report.crop.is_some() || !report.ignored.is_empty() {
        return Err(tl!("Choose a RAW Develop settings file with supported adjustments and no crop.").into());
    }
    settings.validate_changes(&Default::default())?;
    Ok(RawDevelopPreset { name, settings })
}

pub(in super::super) fn upsert_preset(presets: &mut Vec<RawDevelopPreset>, preset: RawDevelopPreset) {
    if let Some(existing) = presets.iter_mut().find(|existing| existing.name == preset.name) {
        *existing = preset;
    } else {
        presets.push(preset);
    }
}

fn defaults(presets: &[RawDevelopPreset]) -> Vec<Entry<RawOpeningDefault>> {
    let mut entries = vec![
        Entry::new(RawOpeningDefault::Factory, tl!("Factory Default").to_string()),
        Entry::new(RawOpeningDefault::Camera, tl!("Camera-Matched Rendering").to_string()),
    ];
    if !presets.is_empty() {
        entries.push(Entry::separator());
        entries.extend(presets.iter().map(|preset| Entry::new(RawOpeningDefault::Preset(preset.name.clone()), preset.name.clone())));
    }
    entries
}

fn camera_choices(presets: &[RawDevelopPreset]) -> Vec<Entry<CameraChoice>> {
    let mut entries = vec![
        Entry::new(CameraChoice::Global, tl!("Use Global Default").to_string()),
        Entry::new(CameraChoice::Specific(RawOpeningDefault::Factory), tl!("Factory Default").to_string()),
        Entry::new(CameraChoice::Specific(RawOpeningDefault::Camera), tl!("Camera-Matched Rendering").to_string()),
    ];
    if !presets.is_empty() {
        entries.push(Entry::separator());
        entries.extend(presets.iter().map(|preset| Entry::new(CameraChoice::Specific(RawOpeningDefault::Preset(preset.name.clone())), preset.name.clone())));
    }
    entries
}

fn put_default(rows: &mut Vec<RawCameraDefault>, model: &CameraModel, choice: CameraChoice) {
    match (rows.iter().position(|row| &row.camera == model), choice) {
        (Some(index), CameraChoice::Global) => {
            rows.remove(index);
        }
        (Some(index), CameraChoice::Specific(default)) => rows[index].default = default,
        (None, CameraChoice::Specific(default)) => rows.push(RawCameraDefault { camera: model.clone(), default }),
        (None, CameraChoice::Global) => {}
    }
}

fn remove_preset(raw: &mut RawDefaults, name: &str) {
    raw.develop_presets.retain(|preset| preset.name != name);
    let removed = RawOpeningDefault::Preset(name.to_owned());
    if raw.opening_default == removed {
        raw.opening_default = RawOpeningDefault::Factory;
    }
    for row in &mut raw.camera_opening_defaults {
        if row.default == removed {
            row.default = RawOpeningDefault::Factory;
        }
    }
}

pub(in super::super) fn rows(ui: &mut egui::Ui, draft: &mut SettingsDraft, cameras: &Cameras) {
    let mut raw: RawDefaults = draft.get("rawDefaults").unwrap_or_default();
    let mut global = raw.opening_default.clone();
    let label = tl!("Global Opening Default");
    Field::new(label.to_string()).id_salt(GLOBAL).show(ui, |ui, _| {
        Select::new(label.to_string(), Bind::bound(&mut global), &defaults(&raw.develop_presets)).id_salt(GLOBAL).show(ui);
    });
    if global != raw.opening_default {
        draft.set(GLOBAL, &global);
    }
    ui.horizontal_wrapped(|ui| {
        if Button::new(tl!("Import RAW Develop Preset…")).tooltip(tl!("Add an XMP file created with Save Settings in RAW Develop.")).show(ui).clicked() {
            ui.data_mut(|data| data.insert_temp(import_id(), true));
        }
        if let RawOpeningDefault::Preset(name) = &global
            && Button::new(tl!("Remove Selected Preset"))
                .tooltip(tl!("Remove this preset and reset its camera defaults to Factory Default."))
                .show(ui)
                .clicked()
        {
            raw.opening_default = global.clone();
            remove_preset(&mut raw, name);
            draft.set(PRESETS, &raw.develop_presets);
            draft.set(GLOBAL, &raw.opening_default);
            draft.set(CAMERAS, &raw.camera_opening_defaults);
            forget_controls(ui.ctx());
        }
    });

    let mut enabled = raw.override_opening_by_camera;
    Checkbox::new(Bind::bound(&mut enabled))
        .label(tl!("Use Specific Defaults by Camera Model"))
        .tooltip(tl!("Override the global opening default for selected camera models."))
        .show(ui);
    if enabled != raw.override_opening_by_camera {
        draft.set(OVERRIDE, &enabled);
    }

    let mut controls: CameraControls = ui.data(|data| data.get_temp(controls_id())).unwrap_or_default();
    if controls.selected.as_ref().is_none_or(|camera| !cameras.contains_key(camera)) {
        controls.selected = cameras.keys().next().cloned();
        controls.choice = current_choice(&raw.camera_opening_defaults, controls.selected.as_ref());
    }
    controls.refresh(&raw.camera_opening_defaults);
    let mut overrides = raw.camera_opening_defaults.clone();
    let choices = camera_choices(&raw.develop_presets);
    camera_rows(ui, cameras, &mut controls, &mut overrides, &choices, enabled);
    controls.saved_choice = current_choice(&overrides, controls.selected.as_ref());
    ui.data_mut(|data| data.insert_temp(controls_id(), controls));
    if overrides != raw.camera_opening_defaults {
        draft.set(CAMERAS, &overrides);
    }
}

fn camera_rows(
    ui: &mut egui::Ui,
    cameras: &Cameras,
    controls: &mut CameraControls,
    overrides: &mut Vec<RawCameraDefault>,
    choices: &[Entry<CameraChoice>],
    enabled: bool,
) {
    let available = enabled && !cameras.is_empty();
    ui.add_enabled_ui(available, |ui| {
        let entries: Vec<_> = if cameras.is_empty() {
            vec![Entry::new(None, tl!("No RAW Images Open").to_string())]
        } else {
            cameras
                .iter()
                .map(|(model, serials)| {
                    let mut label = model.name();
                    if controls.serials && !serials.is_empty() {
                        label = format!("{label} ({})", serials.iter().cloned().collect::<Vec<_>>().join(", "));
                    }
                    Entry::new(Some(model.clone()), label)
                })
                .collect()
        };
        let label = tl!("Available Camera Models");
        let previous_camera = controls.selected.clone();
        Field::new(label.to_string()).id_salt("available_cameras").show(ui, |ui, _| {
            Select::new(label.to_string(), Bind::bound(&mut controls.selected), &entries).id_salt("available_cameras").enabled(available).show(ui);
        });
        if controls.selected != previous_camera {
            controls.choice = current_choice(overrides, controls.selected.as_ref());
        }
        Checkbox::new(Bind::bound(&mut controls.serials)).label(tl!("Show Serial Numbers")).enabled(available).show(ui);
        let label = tl!("Default for Selected Camera");
        Field::new(label.to_string()).id_salt("new_camera_default").show(ui, |ui, _| {
            Select::new(label.to_string(), Bind::bound(&mut controls.choice), choices).id_salt("new_camera_default").enabled(available).show(ui);
        });
        if Button::new(tl!("Set Camera Default")).enabled(available).show(ui).clicked()
            && let Some(camera) = &controls.selected
        {
            put_default(overrides, camera, controls.choice.clone());
        }
    });
    if !overrides.is_empty() {
        let mut edit = None;
        egui::Grid::new("raw_develop_camera_defaults").num_columns(2).show(ui, |ui| {
            Text::new(tl!("Camera Model")).show(ui);
            Text::new(tl!("Opening Default")).show(ui);
            ui.end_row();
            for row in overrides.iter() {
                let camera = row.camera.name();
                Text::new(camera.clone()).show(ui);
                let label = crate::i18n::fmt(tl!("Opening Default for {camera}"), &[("camera", &camera)]);
                let current = CameraChoice::Specific(row.default.clone());
                let mut picked = current.clone();
                Select::new(label, Bind::bound(&mut picked), choices).id_salt((&row.camera.make, &row.camera.model)).enabled(available).show(ui);
                if picked != current {
                    edit = Some((row.camera.clone(), picked));
                }
                ui.end_row();
            }
        });
        if let Some((model, choice)) = edit {
            put_default(overrides, &model, choice);
            if controls.selected.as_ref() == Some(&model) {
                controls.choice = current_choice(overrides, Some(&model));
            }
        }
    }
}

fn current_choice(overrides: &[RawCameraDefault], model: Option<&CameraModel>) -> CameraChoice {
    model.and_then(|model| overrides.iter().find(|row| &row.camera == model)).map_or(CameraChoice::Global, |row| CameraChoice::Specific(row.default.clone()))
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    use super::super::super::tests::{app_with_store, prefs_harness};

    #[test]
    fn reset_refreshes_the_selected_camera_without_discarding_an_uncommitted_edit() {
        use super::*;
        let camera = CameraModel { make: "Test".into(), model: "One".into() };
        let mut controls = CameraControls { selected: Some(camera.clone()), ..Default::default() };
        let rows = [RawCameraDefault { camera, default: RawOpeningDefault::Factory }];
        controls.refresh(&rows);
        assert_eq!(controls.choice, CameraChoice::Specific(RawOpeningDefault::Factory));
        controls.choice = CameraChoice::Specific(RawOpeningDefault::Camera);
        controls.refresh(&rows);
        assert_eq!(controls.choice, CameraChoice::Specific(RawOpeningDefault::Camera));
        controls.refresh(&[]);
        assert_eq!(controls.choice, CameraChoice::Global);
    }

    #[test]
    fn saved_raw_develop_settings_can_be_imported_as_a_preset() {
        let mut adjustments = photocraft_algo::camera_raw::CameraRaw::default();
        adjustments.exposure = 0.75;
        let xmp = photocraft_io::camera_raw_xmp::save(&adjustments);
        let preset = super::parse_preset("Studio.xmp", xmp.as_bytes()).unwrap();
        assert_eq!(preset.name, "Studio");
        assert!(preset.settings.exposure > 0.0);
    }

    #[test]
    fn removing_a_preset_resets_only_its_global_and_camera_references() {
        use super::*;
        let preset = RawOpeningDefault::Preset("Studio".into());
        let camera = CameraModel { make: "Test".into(), model: "One".into() };
        let other = CameraModel { make: "Test".into(), model: "Two".into() };
        let mut raw = RawDefaults {
            opening_default: preset.clone(),
            develop_presets: vec![RawDevelopPreset { name: "Studio".into(), settings: Default::default() }],
            camera_opening_defaults: vec![RawCameraDefault { camera, default: preset }, RawCameraDefault { camera: other, default: RawOpeningDefault::Camera }],
            ..Default::default()
        };
        remove_preset(&mut raw, "Studio");
        assert!(raw.develop_presets.is_empty());
        assert_eq!(raw.opening_default, RawOpeningDefault::Factory);
        assert_eq!(raw.camera_opening_defaults[0].default, RawOpeningDefault::Factory);
        assert_eq!(raw.camera_opening_defaults[1].default, RawOpeningDefault::Camera);
    }

    #[test]
    fn override_controls_are_disabled_without_an_open_raw() {
        let (_, store) = app_with_store();
        let h = prefs_harness(&store, "rawDefaults", egui::vec2(1280.0, 900.0), |app| {
            app.run("prefs.set", json!({"path": super::OVERRIDE, "value": true})).unwrap();
            app.run("prefs.set", json!({"path": super::CAMERAS, "value": [{"camera":{"make":"Test","model":"One"},"default":"camera"}]})).unwrap();
        });
        assert!(!h.get_by_role_and_label(Role::ComboBox, "Global Opening Default").accesskit_node().is_disabled());
        assert!(h.get_by_role_and_label(Role::ComboBox, "Available Camera Models").accesskit_node().is_disabled());
        assert!(h.get_by_role_and_label(Role::CheckBox, "Show Serial Numbers").accesskit_node().is_disabled());
        assert!(h.get_by_role_and_label(Role::Button, "Set Camera Default").accesskit_node().is_disabled());
        assert!(h.get_by_role_and_label(Role::ComboBox, "Opening Default for Test One").accesskit_node().is_disabled());
    }
}
