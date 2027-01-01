//! #27910: with a layer mask, an alpha channel or one colour channel targeted, Fill greys Preserve Transparency (off) and
//! the Mode entries one channel can't take. The remembered values come back on the composite.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

use super::*;
use crate::smart_filter_dialog::tests::{cancel, confirm, set};

const GREYED: [&str; 8] = ["behind", "clear", "darkerColor", "lighterColor", "hue", "saturation", "color", "luminosity"];

/// An RGB document with a pixel layer that has a mask, and an alpha channel "Alpha 1"; the composite is targeted.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    target(&mut app, "composite");
    app
}

fn target(app: &mut PhotocraftApp, channel: &str) {
    app.run("channel.target", json!({"channel": channel})).unwrap();
}

fn fields(app: &PhotocraftApp, id: DialogId) -> (Option<String>, Option<bool>) {
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("a hosted dialog");
    (dialog.fields().text("mode").map(str::to_owned), dialog.fields().bool("preserveTransparency"))
}

fn takes(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) -> bool {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).is_ok()
}

/// The keys as the dialog lists them: a blend mode's key, or the painting mode's own.
fn key(name: &str) -> String {
    photocraft_engine::commands::parse_blend(name).map_or(name.to_string(), |m| m.key().to_string())
}

#[test]
fn a_mask_or_one_channel_greys_the_options_and_keeps_the_remembered_ones() {
    for channel in ["mask", "Alpha 1", "red"] {
        for remembered in ["hue", "behind"] {
            let mut app = app();
            let id = open(&mut app);
            set(&mut app, id, "contents", json!("black"));
            set(&mut app, id, "preserveTransparency", json!(true));
            set(&mut app, id, "mode", json!(remembered));
            // With Behind the box is greyed but keeps its tick, which is remembered too.
            confirm(&mut app, id);

            target(&mut app, channel);
            let id = open(&mut app);
            assert_eq!(fields(&app, id), (Some("normal".into()), Some(false)), "{channel}, {remembered} remembered: opens on Normal, unticked");
            assert!(!takes(&mut app, id, "preserveTransparency", json!(true)), "{channel}: Preserve Transparency greyed");
            for mode in GREYED {
                assert!(!takes(&mut app, id, "mode", json!(key(mode))), "{channel}: {mode} greyed");
            }
            assert!(takes(&mut app, id, "mode", json!("multiply")), "{channel}: Multiply enabled");
            let steps = app.session.active().unwrap().history.past_len();
            confirm(&mut app, id);
            assert!(app.session.active().unwrap().history.past_len() > steps, "{channel}: OK fills");

            target(&mut app, "composite");
            let id = open(&mut app);
            assert_eq!(fields(&app, id), (Some(remembered.into()), Some(true)), "{channel}: the remembered values come back");
            cancel(&mut app, id);
        }
    }
}

#[test]
fn the_composite_keeps_every_option() {
    let mut app = app();
    let id = open(&mut app);
    assert!(takes(&mut app, id, "preserveTransparency", json!(true)));
    for mode in GREYED {
        assert!(takes(&mut app, id, "mode", json!(key(mode))), "{mode} enabled");
    }
    cancel(&mut app, id);
}
