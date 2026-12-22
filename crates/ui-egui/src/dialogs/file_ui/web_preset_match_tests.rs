//! #26479: Save for Web's Preset field follows the settings. Switching the format from GIF to JPEG lands on JPEG
//! Medium, so the field shows that name; picking WBMP matches no preset, so the field shows `[Unnamed]`.

use craft::ui::patterns::form_dialogs::{HostedSaveForWeb, WebFormat, WebPreset};
use photocraft_engine::web_cmds;

use super::tests::{app, set_option};
use super::*;

/// The engine's presets, as the dialog gets them.
fn engine_presets() -> Vec<WebPreset> {
    web_cmds::PRESETS
        .iter()
        .filter_map(|name| web_cmds::preset_settings(name).map(|st| WebPreset::new(name.to_string(), options_of(&st.to_params()))))
        .collect()
}

/// The names of the presets the open dialog's settings match: the field shows the one, or `[Unnamed]` for none.
fn matched(app: &PhotocraftApp, id: DialogId) -> Vec<String> {
    let current = app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").current().clone();
    engine_presets().into_iter().filter(|preset| preset.is_set_in(&current)).map(|preset| preset.name).collect()
}

fn format_of(app: &PhotocraftApp, id: DialogId) -> WebFormat {
    app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").current().format
}

#[test]
fn gif_to_jpeg_lands_on_jpeg_medium() {
    let mut app = app();
    let id = open_web(&mut app).expect("an open document");
    set_option(&mut app, id, "preset", json!("GIF 32 Dithered"));
    assert_eq!(matched(&app, id), ["GIF 32 Dithered"], "the picked preset is current");

    set_option(&mut app, id, "format", json!(WebFormat::Jpeg));
    assert_eq!(matched(&app, id), ["JPEG Medium"], "GIF to JPEG applies JPEG Medium, so the field shows its name");
    let current = app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").current().clone();
    let medium = web_cmds::preset_settings("JPEG Medium").expect("JPEG Medium is an engine preset");
    assert_eq!(current.quality, options_of(&medium.to_params()).quality, "with the quality of JPEG Medium");
}

#[test]
fn picking_wbmp_matches_no_preset() {
    let mut app = app();
    let id = open_web(&mut app).expect("an open document");
    set_option(&mut app, id, "preset", json!("GIF 32 Dithered"));
    set_option(&mut app, id, "format", json!(WebFormat::Wbmp));
    assert_eq!(format_of(&app, id), WebFormat::Wbmp);
    assert!(matched(&app, id).is_empty(), "WBMP matches no preset, so the field shows [Unnamed]: {:?}", matched(&app, id));
}
