//! #26486: Save for Web's Matte is a list (None, Eyedropper Color, Foreground Color, Background Color, White,
//! Black, Other...) with a swatch. The list itself is the framework's; here the app gives it the foreground and
//! background colours, reads the engine's `matte` into an entry and sends the chosen entry back as that parameter:
//! `none`, or the colour.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedSaveForWeb, SAVE_PATH_KEY, WebFormat, WebMatte};

use photocraft_engine::web_cmds;

use super::tests::{app, pass, set_option};
use super::web::params_of;
use super::*;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// An app whose foreground is red and background blue, with Save for Web open on its document.
fn opened() -> (Box<PhotocraftApp>, DialogId) {
    let mut app = app();
    app.session.tools.foreground = RED;
    app.session.tools.background = BLUE;
    let id = open_web(&mut app).expect("an open document");
    (app, id)
}

fn dialog(app: &mut PhotocraftApp, id: DialogId) -> &mut HostedSaveForWeb {
    app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open")
}

/// The `matte` parameter the dialog's current settings export with.
fn matte_param(app: &mut PhotocraftApp, id: DialogId) -> Value {
    params_of(dialog(app, id).current(), false)["matte"].clone()
}

#[test]
fn each_matte_entry_reaches_the_export_as_the_matte_parameter() {
    let (mut app, id) = opened();
    for (entry, want) in [
        (WebMatte::None, json!("none")),
        (WebMatte::White, json!("#ffffff")),
        (WebMatte::Black, json!("#000000")),
        (WebMatte::Foreground, json!("#ff0000")),
        (WebMatte::Background, json!("#0000ff")),
    ] {
        set_option(&mut app, id, "matteKind", json!(entry));
        assert_eq!(matte_param(&mut app, id), want, "{entry:?}");
    }
}

#[test]
fn a_picked_colour_is_the_matte_and_reads_as_other() {
    let (mut app, id) = opened();
    set_option(&mut app, id, "matte", json!([51, 102, 153]));
    assert_eq!(dialog(&mut app, id).current().matte_kind, WebMatte::Other);
    assert_eq!(matte_param(&mut app, id), json!("#336699"));
}

#[test]
fn the_dialog_opens_on_the_entry_the_settings_name() {
    // Settings without a matte (a scripted export's) open on None, the presets on White.
    assert_eq!(options_of(&json!({"matte": "none"})).matte_kind, WebMatte::None);
    for name in web_cmds::PRESETS {
        let preset = options_of(&web_cmds::preset_settings(name).expect("a preset").to_params());
        assert_eq!(preset.matte_kind, WebMatte::White, "{name}");
    }
    assert_eq!(options_of(&json!({"matte": "#000000"})).matte_kind, WebMatte::Black);
    let other = options_of(&json!({"matte": "#336699"}));
    assert_eq!((other.matte_kind, other.matte_color()), (WebMatte::Other, Some([51, 102, 153])));
    // Each reads back as the parameter it came from.
    for matte in ["none", "#ffffff", "#000000", "#336699"] {
        assert_eq!(params_of(&options_of(&json!({"matte": matte})), false)["matte"], json!(matte));
    }
}

#[test]
fn the_export_runs_with_the_chosen_matte() {
    let dir = std::env::temp_dir().join(format!("pc-webui-matte-menu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (entry, want) in [(WebMatte::None, "none"), (WebMatte::Black, "#000000"), (WebMatte::Background, "#0000ff")] {
        let (mut app, id) = opened();
        set_option(&mut app, id, "format", json!(WebFormat::Gif));
        set_option(&mut app, id, "matteKind", json!(entry));
        dialog(&mut app, id).answer_path(SAVE_PATH_KEY, dir.join("matte.gif"));
        pass(&mut app);
        let ctx = app.ctx().clone();
        if app.framework.dialogs.get_by_id::<HostedSaveForWeb>(id).is_some() {
            crate::dialogs::confirm(&mut app, &ctx, id).expect("OK needs the path answered");
        }
        take(&mut app, &ctx);
        let (command, params) = app.session.journal.last().cloned().expect("the export ran");
        assert_eq!(command, WEB_COMMAND);
        assert_eq!(params["matte"], json!(want), "{entry:?}: {params}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
