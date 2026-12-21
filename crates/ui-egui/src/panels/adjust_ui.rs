//! Properties-panel editor for the Color Lookup adjustment layer.
//!
//! It commits through `layer.setAdjustment` (which merges the params into the current values) on
//! every change, since its table isn't in the params. The other kinds, Selective Color included,
//! are edited by `adjust_editors`.

use std::path::PathBuf;

use craft::behavior::EditEvent;
// PLAN: `craft::cms` needs the umbrella's `cms` feature in crates/ui-egui/Cargo.toml (not in this set).
use craft::cms::lutfile::{LutError, LutFile, write_cube};
use craft::color_ui::ui::{LutChoice, LutPicker};
use craft::host::{PickRequest, Picked};
use craft::ui::choice::{Checkbox, Radio, RadioGroup};
use craft::ui::contract::{Bind, Entry, Props as _, Show, ShowContainer};
use craft::ui::pickers::Select;
use craft::ui::sections::GroupBox;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Adjustment, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The choice a built-in look id stands for; `none` is no LUT.
fn builtin_choice(id: &str) -> LutChoice {
    photocraft_engine::adjust_cmds::LOOKS.iter().find(|(known, _)| *known == id).map_or(LutChoice::None, |(known, _)| LutChoice::Builtin(known))
}

/// The picker's choice for a Color Lookup layer: none, a built-in look by its title, else the LUT the layer
/// holds (the picker shows it as its folder row when the folder has a file of that name).
fn choice_of(adj: &Adjustment) -> LutChoice {
    let Adjustment::ColorLookup { name, lut, size, .. } = adj else { return LutChoice::None };
    if lut.is_none() {
        return LutChoice::None;
    }
    match photocraft_engine::adjust_cmds::LOOKS.iter().find(|(_, title)| title == name) {
        Some((id, _)) => LutChoice::Builtin(id),
        None => LutChoice::loaded(name.clone(), *size as usize),
    }
}

/// `layer.setAdjustment` params for a picked choice: a folder file is read and embedded like Load 3D LUT…
/// does. `None` for the LUT the layer already holds, which is no pick.
fn params_of(choice: &LutChoice) -> Option<Value> {
    match choice {
        LutChoice::None => Some(json!({"lut": "none"})),
        LutChoice::Builtin(id) => Some(json!({"lut": id})),
        LutChoice::Folder(path) => Some(json!({"file": path.to_string_lossy()})),
        _ => None,
    }
}

/// The built-in look a wheel or arrow step proposes, for the live preview; the picker steps over those only.
fn preview_id(choice: &LutChoice) -> Option<&str> {
    match choice {
        LutChoice::None => Some("none"),
        LutChoice::Builtin(id) => Some(id),
        _ => None,
    }
}

/// Runs `params` on the layer and ends the preview. Errors (an unreadable LUT file) land in the status bar.
fn set_adjustment(app: &mut PhotocraftApp, layer: LayerId, mut params: Value) {
    params["layer"] = json!(layer.0);
    params["coalesce"] = json!(crate::adjust_editors::layer_key(app, layer, "colorLookup"));
    if let Err(e) = app.run("layer.setAdjustment", params) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    app.live_adjust = None;
}

/// Embeds the LUT Load 3D LUT… read in `layer`, or reports why it could not be read and changes nothing.
fn apply_loaded(app: &mut PhotocraftApp, layer: LayerId, loaded: Result<LutFile, LutError>) {
    match loaded {
        Ok(lut) => {
            set_adjustment(app, layer, json!({"fileName": format!("{}.cube", lut.title), "data": write_cube(&lut)}));
        }
        Err(e) => {
            app.ui.status = e.0;
            app.ui.status_error = true;
        }
    }
}

/// The mutually exclusive sources for Color Lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Lookup {
    Lut,
    Abstract,
    DeviceLink,
}

impl Lookup {
    pub(crate) fn profile_key(self) -> &'static str {
        match self {
            Self::Abstract => "abstract",
            Self::DeviceLink => "deviceLink",
            Self::Lut => "lut",
        }
    }
}

/// A profile radio and dropdown, shared between the Image Adjustments dialog and Properties.
pub(crate) fn profile_controls(ui: &mut egui::Ui, kind: Lookup, selected: Option<&str>, enabled: bool) -> bool {
    let (label, name, load) = match kind {
        Lookup::Abstract => (tl!("Abstract"), tl!("Abstract Profile"), tl!("Load Abstract Profile…")),
        _ => (tl!("Device Link"), tl!("Device Link Profile"), tl!("Load DeviceLink Profile…")),
    };
    ui.add_enabled_ui(enabled, |ui| Radio::new(kind).label(label).show(ui));
    let entries = [Entry::new(1u8, load), Entry::new(2u8, tl!("Other")).enabled(false)];
    ui.add_enabled_ui(enabled, |ui| Select::new(name, Bind::given(0u8), &entries).unlisted_label(selected.unwrap_or(load).to_owned()).show(ui))
        .inner
        .events
        .committed()
        .is_some()
}

pub(crate) fn profile_request() -> PickRequest {
    PickRequest::open("iccProfile").title(tl!("Load")).filter(tl!("ICC Profile"), &["icc", "icm"])
}

/// Validate the file before changing any selection. The embedded payload works on the web,
/// survives smart-filter replay and does not rely on a path from a temporary picker result.
pub(crate) fn picked_profile_params(picked: Picked, kind: Lookup) -> Result<Option<Value>, String> {
    let limit = photocraft_compose::adjust::lookup_profile::MAX_PROFILE_BYTES;
    let (name, bytes) = match picked {
        Picked::Paths(paths) => {
            let Some(path) = paths.into_iter().next() else { return Ok(None) };
            let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
            let bytes = photocraft_format::read_file_limited(&path, limit as u64).map_err(|error| format!("{name}: {error}"))?;
            (name, bytes)
        }
        Picked::Contents(files) => {
            let Some(file) = files.into_iter().next() else { return Ok(None) };
            file
        }
        Picked::Saved { .. } => return Err(crate::file_dialog::UNEXPECTED.into()),
        Picked::Unavailable(error) | Picked::Failed(error) => return Err(error),
        _ => return Ok(None),
    };
    if bytes.len() > limit {
        return Err(tl!("The ICC profile exceeds the 32 MiB limit.").to_owned());
    }
    let params = json!({(kind.profile_key()): {"data": photocraft_paint::tile::b64_encode(&bytes)}, "fileName": name});
    match photocraft_engine::adjust_cmds::lookup_from_params(&params, None) {
        Ok(_) => Ok(Some(params)),
        Err(photocraft_engine::EngineError::BadParams { msg, .. }) => Err(match msg.as_str() {
            "The selected profile is not an abstract profile." => tl!("The selected profile is not an abstract profile.").to_owned(),
            "The selected profile is not a device link profile." => tl!("The selected profile is not a device link profile.").to_owned(),
            _ => msg,
        }),
        Err(error) => Err(error.to_string()),
    }
}

fn ask_profile(app: &mut PhotocraftApp, layer: LayerId, kind: Lookup) {
    use photocraft_doc::LayerContent;

    let Some(owner) = app.session.active_tracked().map(|state| state.source()) else { return };
    let asked = app.ask_file(profile_request(), move |app, picked| {
        // The command edits the active document. A reopened copy can reuse the persisted
        // document and layer IDs, but never the original open instance's source.
        if !app.session.active_tracked().is_some_and(|state| {
            state.source() == owner
                && matches!(state.doc.layer(layer).map(|layer| &layer.content), Some(LayerContent::Adjustment(Adjustment::ColorLookup { .. })))
        }) {
            return Ok(Value::Null);
        }
        if let Some(params) = picked_profile_params(picked, kind)? {
            set_adjustment(app, layer, params);
        }
        Ok(Value::Null)
    });
    if let Err(error) = asked
        && error != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::report_error(app, error);
    }
}

/// A Data Order or Table Order radio pair over the kept `.cube`'s order, `bgr` being the BGR choice, in a group box
/// captioned `label` as the reference application has it (#25618).
fn order_pair(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: LayerId, key: &str, label: &'static str, bgr: bool) {
    let mut committed = None;
    GroupBox::new(label, None).fill(false).show(ui, |ui, _| {
        let pair = RadioGroup::new(label, Bind::given(bgr)).show(ui, |ui, _| {
            ui.horizontal(|ui| {
                Radio::new(false).label(tl!("RGB")).description(label).show(ui);
                Radio::new(true).label(tl!("BGR")).description(label).show(ui);
            });
        });
        committed = pair.output.events.committed().copied();
    });
    if let Some(bgr) = committed {
        set_adjustment(app, id, json!({ key: if bgr { "bgr" } else { "rgb" } }));
    }
}

/// The Color Lookup layer's controls, as the reference application lays them out: three radio rows, 3DLUT File,
/// Abstract and Device Link, each with its dropdown; the Dither checkbox; and Data Order and Table Order while a `.cube`
/// is the LUT. There is no interpolation choice: a new layer interpolates tetrahedrally, as the dialog does (#18364);
/// an agent can still set `interpolation` through `layer.setAdjustment`.
pub fn color_lookup_editor(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: LayerId, adj: &Adjustment) {
    let Adjustment::ColorLookup { dither, source, lut, name, .. } = adj else { return };
    let selected = match source.as_ref().map(|source| source.format) {
        Some(photocraft_doc::adjust::LutFormat::AbstractProfile) => Lookup::Abstract,
        Some(photocraft_doc::adjust::LutFormat::DeviceLinkProfile) => Lookup::DeviceLink,
        _ => Lookup::Lut,
    };
    // A 3D LUT is an RGB table: 8-bit CMYK and Lab documents grey its row, and 8-bit Lab greys Device Link too (#25617);
    // the other depths are not measured and keep today's rows.
    let (mode, depth) = app.session.active().map_or((None, None), |d| (Some(d.doc.mode), Some(d.doc.depth)));
    let measured = depth == Some(SampleType::U8);
    let lut_row = !(measured && matches!(mode, Some(ColorMode::Cmyk | ColorMode::Lab)));
    let device_link_row = !(measured && mode == Some(ColorMode::Lab));
    let mut shown = choice_of(adj);
    if let Some((layer, params)) = &app.live_adjust
        && *layer == id
        && let Some(preview) = params.get("lut").and_then(Value::as_str)
    {
        shown = builtin_choice(preview);
    }
    let folder = Some(app.session.prefs().file_handling.lut_folder.clone()).filter(|f| !f.is_empty()).map(PathBuf::from);
    let mut picked = None;
    let mut asked = None;
    let rows = RadioGroup::new(tl!("Lookup"), Bind::given(selected)).show(ui, |ui, _| {
        egui::Grid::new(("colorLookupRows", id.0)).num_columns(2).show(ui, |ui| {
            ui.add_enabled_ui(lut_row, |ui| Radio::new(Lookup::Lut).label(tl!("3DLUT File")).show(ui));
            if lut_row || lut.is_none() {
                // A new layer's face reads Load 3D LUT..., with no separate None entry (#25618).
                let mut picker = LutPicker::new(Bind::given(shown.clone())).load_prompt();
                if let Some(folder) = &folder {
                    picker = picker.folder(folder.clone());
                }
                picked = Some(ui.add_enabled_ui(lut_row, |ui| picker.show(ui)).inner);
            } else {
                // The layer keeps its LUT for a later conversion to RGB; the greyed face reads Other.
                let other = [Entry::new(true, tl!("Other"))];
                ui.add_enabled_ui(false, |ui| Select::new(tl!("3DLUT File"), Bind::given(true), &other).show(ui));
            }
            ui.end_row();
            for kind in [Lookup::Abstract, Lookup::DeviceLink] {
                let on = kind == Lookup::Abstract || device_link_row;
                if profile_controls(ui, kind, (selected == kind).then_some(name.as_str()), on) {
                    asked = Some(kind);
                }
                ui.end_row();
            }
        });
    });
    match rows.output.events.committed().copied() {
        Some(Lookup::Lut) if selected != Lookup::Lut => set_adjustment(app, id, json!({"lut": "none"})),
        Some(kind) if kind != Lookup::Lut => asked = Some(kind),
        _ => {}
    }
    if let Some(out) = picked {
        for event in &out.edit.events {
            match event {
                EditEvent::Update { value, .. } => {
                    if let Some(look) = preview_id(value) {
                        app.live_adjust = Some((id, json!({"lut": look})));
                    }
                }
                EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
                    if let Some(params) = params_of(after) {
                        set_adjustment(app, id, params);
                    }
                }
                EditEvent::Cancel { .. } => app.live_adjust = None,
                _ => {}
            }
        }
        if let Some(loaded) = out.loaded {
            apply_loaded(app, id, loaded);
        }
    }
    if let Some(kind) = asked {
        ask_profile(app, id, kind);
    }
    let dithered = Checkbox::new(Bind::given(*dither)).label(tl!("Dither")).enabled(selected == Lookup::Lut).show(ui);
    if let Some(on) = dithered.events.committed().copied() {
        set_adjustment(app, id, json!({"dither": on}));
    }
    // Data Order and Table Order apply to a 3D `.cube` only (the engine leaves a 1D one as it is), so they show while
    // one is the LUT.
    if let Some(src) =
        source.as_ref().filter(|src| src.format == photocraft_doc::adjust::LutFormat::Cube && photocraft_engine::adjust_cmds::is_3d_cube(&src.bytes))
    {
        order_pair(app, ui, id, "dataOrder", tl!("Data Order"), src.data_order_bgr);
        order_pair(app, ui, id, "tableOrder", tl!("Table Order"), !src.table_order_rgb);
    }
}

#[cfg(test)]
mod lookup_picker_tests {
    use super::*;

    const CUBE: &str = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";

    fn color_lookup_layer(app: &mut PhotocraftApp) -> LayerId {
        app.run("file.new", json!({"width": 16, "height": 12})).unwrap();
        LayerId(app.run("layer.newAdjustmentLayer.colorLookup", json!({})).unwrap()["layer"].as_u64().unwrap())
    }

    fn adjustment(app: &PhotocraftApp, layer: LayerId) -> Adjustment {
        match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
            photocraft_doc::LayerContent::Adjustment(adj) => adj.clone(),
            other => panic!("not an adjustment: {}", other.kind_name()),
        }
    }

    #[test]
    fn chosen_lut_is_embedded_into_the_requested_adjustment_layer() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let layer = color_lookup_layer(&mut app);
        let mut lut = craft::cms::lutfile::parse("custom.cube", CUBE.as_bytes()).unwrap();
        lut.title = "custom".into();
        apply_loaded(&mut app, layer, Ok(lut));
        let adj = adjustment(&app, layer);
        assert!(matches!(&adj, Adjustment::ColorLookup { name, lut: Some(_), size: 2, .. } if name.contains("custom")), "{adj:?}");
    }

    /// #6558: a LUT folder file is picked by its path and embedded; the layer then holds a LUT named after the file.
    #[test]
    fn lut_folder_files_are_offered_and_embedded() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("film.cube");
        std::fs::write(&path, CUBE).unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let layer = color_lookup_layer(&mut app);
        assert_eq!(choice_of(&adjustment(&app, layer)), LutChoice::None);
        assert_eq!(params_of(&LutChoice::None), Some(json!({"lut": "none"})));
        assert_eq!(params_of(&LutChoice::loaded("x", 2)), None, "the held LUT is no pick");
        let (id, label) = photocraft_engine::adjust_cmds::LOOKS[0];
        set_adjustment(&mut app, layer, params_of(&LutChoice::Builtin(id)).unwrap());
        assert_eq!(choice_of(&adjustment(&app, layer)), LutChoice::Builtin(id), "{label}");
        let pick = LutChoice::Folder(path.clone());
        assert_eq!(params_of(&pick), Some(json!({"file": path.to_str().unwrap()})));
        set_adjustment(&mut app, layer, params_of(&pick).unwrap());
        assert_eq!(choice_of(&adjustment(&app, layer)), LutChoice::loaded("film.cube", 2));
    }

    #[test]
    fn lookup_edits_and_reset_undo_together_until_the_target_changes() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let layer = color_lookup_layer(&mut app);
        let other = app.session.active().unwrap().doc.layers[0].id;
        app.run("layer.setAdjustment", json!({"layer": layer.0, "data": CUBE, "fileName": "start.cube", "dither": false})).unwrap();
        let original = adjustment(&app, layer);
        let steps = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
        let before = steps(&app);
        set_adjustment(&mut app, layer, json!({"dataOrder": "bgr"}));
        set_adjustment(&mut app, layer, json!({"tableOrder": "rgb"}));
        set_adjustment(&mut app, layer, json!({"dither": true}));
        set_adjustment(&mut app, layer, json!({"lut": "warm"}));
        let current = adjustment(&app, layer);
        assert_eq!(choice_of(&current), LutChoice::Builtin("warm"));
        let reset = crate::adjust_editors::layer_reset(&mut app, layer, &current);
        app.run("layer.setAdjustment", reset).unwrap();
        let cleared = adjustment(&app, layer);
        assert_eq!(choice_of(&cleared), LutChoice::None);
        assert_eq!(steps(&app), before + 1);

        for id in [other, layer] {
            app.run("layer.select", json!({"layer": id.0})).unwrap();
        }
        set_adjustment(&mut app, layer, json!({"dither": false}));
        assert_eq!(steps(&app), before + 2);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(adjustment(&app, layer), cleared);
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(adjustment(&app, layer), original);
    }

    #[test]
    fn invalid_lut_does_not_modify_the_existing_adjustment() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let layer = color_lookup_layer(&mut app);
        let before = adjustment(&app, layer);
        apply_loaded(&mut app, layer, Err(LutError("broken.cube: invalid LUT".into())));
        assert_eq!(adjustment(&app, layer), before);
        assert!(app.ui.status_error && app.ui.status.contains("broken.cube"));
    }
}

#[cfg(test)]
use craft::cms;

#[cfg(test)]
#[test]
fn profile_picker_applies_to_its_open_document_only() {
    use std::sync::Arc;

    use craft::host::ScriptedFiles;
    use photocraft_doc::LayerContent;

    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files.clone()), ..Default::default() });
    app.run("file.new", json!({"width": 4, "height": 4, "background": "#a36c39"})).unwrap();
    app.run("layer.newAdjustmentLayer.colorLookup", json!({})).unwrap();
    let initial = app.session.active_tracked().unwrap();
    let layer = initial.active_layer.unwrap();
    let owner = initial.source();
    let persisted_id = initial.doc.id;
    let saved = photocraft_format::save_to_bytes(&initial.doc, &Default::default()).unwrap();
    let bytes = crate::color_lookup_profile_fixture::fixture(cms::ProfileClass::DeviceLink);
    let rgb = [0.6, 0.4, 0.2];
    assert_ne!(crate::color_lookup_profile_fixture::expected(&bytes, rgb), rgb);

    let has_profile = |app: &PhotocraftApp| {
        let content = &app.session.active().unwrap().doc.layer(layer).unwrap().content;
        matches!(content, LayerContent::Adjustment(Adjustment::ColorLookup { source: Some(source), .. }) if source.bytes.as_ref() == &bytes)
    };
    let answer = || files.answer(Picked::Contents(vec![("authored.icc".into(), bytes.clone())])).unwrap();

    let steps = app.session.active().unwrap().history.past_len();
    ask_profile(&mut app, layer, Lookup::DeviceLink);
    answer();
    app.poll_file_dialog();
    assert!(has_profile(&app));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);

    ask_profile(&mut app, layer, Lookup::DeviceLink);
    app.run("file.close", json!({})).unwrap();
    let reopened = photocraft_format::load_from_bytes(&saved).unwrap();
    assert_eq!(reopened.id, persisted_id);
    app.session.add_document(reopened, None);
    let reopened = app.session.active_tracked().unwrap();
    assert_eq!(reopened.doc.id, persisted_id, "the persisted ID alone must not admit the old result");
    assert_ne!(reopened.source(), owner);
    let steps = reopened.history.past_len();
    assert!(!has_profile(&app));
    answer();
    app.poll_file_dialog();
    assert!(!has_profile(&app));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
}
