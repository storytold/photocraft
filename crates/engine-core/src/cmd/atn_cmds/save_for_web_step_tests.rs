//! A Save for Web step saved to an Actions file keeps every option that changes the written files, or saving reports it.

use super::*;
use crate::actions_cmds::ActionStep;
use crate::web_cmds::WebSettings;

const COMMAND: &str = "file.export.saveForWebLegacy";

fn action(params: Value) -> Action {
    Action { name: "Web".into(), steps: vec![ActionStep::new(COMMAND, params)], ..Default::default() }
}

#[test]
fn a_step_the_file_can_hold_plays_with_the_same_settings_after_a_reload() {
    for params in [
        // What the dialog records with its options left alone.
        json!({"path": "/tmp/a.gif", "format": "gif", "palette": "selective", "colors": 64, "dither": "diffusion", "ditherAmount": 88, "transparency": true, "matte": "#ffffff", "metadata": "copyright", "convertToSrgb": true, "percent": 100, "resample": "bicubic", "webSnap": 0, "lossy": 0}),
        // Without a matte there is none, and a preset brings its own options.
        json!({"path": "/tmp/a.gif", "format": "gif"}),
        json!({"path": "/tmp/a.jpg", "preset": "JPEG Low"}),
        json!({"path": "/tmp/a.gif", "preset": "GIF 32 Dithered"}),
    ] {
        let (bytes, skipped) = export("Set", &[&action(params.clone())], &[], false).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert!(skipped.is_empty(), "{params}");
        let reloaded = import(&bytes).unwrap().actions[0].steps[0].params.clone();
        let settings = |p: &Value| WebSettings::from_params(p, COMMAND).unwrap();
        assert_eq!(settings(&reloaded), settings(&params), "{params}");
    }
    // Options the format does not use change nothing, so they do not stop the save.
    for params in [
        json!({"path": "/tmp/a.jpg", "format": "jpeg", "dither": "none", "palette": "adaptive", "lossy": 60}),
        json!({"path": "/tmp/a.png", "format": "png8", "lossy": 60}),
    ] {
        export("Set", &[&action(params.clone())], &[], false).unwrap_or_else(|e| panic!("{params}: {e}"));
    }
}

#[test]
fn a_step_with_an_option_the_file_cannot_hold_is_reported() {
    for (key, value) in [
        ("lossy", json!(60)),
        ("dither", json!("none")),
        ("ditherAmount", json!(50)),
        ("palette", json!("adaptive")),
        ("webSnap", json!(20)),
        ("colorTable", json!(["#000000", "#ffffff"])),
        ("metadata", json!("all")),
        ("convertToSrgb", json!(false)),
        ("percent", json!(50)),
        ("width", json!(320)),
        ("dir", json!("/tmp/site")),
        ("slices", json!("all")),
    ] {
        let mut params = json!({"path": "/tmp/a.gif", "format": "gif"});
        params[key] = value;
        let action = action(params);
        assert!(export("Set", &[&action], &[], false).is_err(), "{key}: the save is refused");
        let (_, skipped) = export("Set", &[&action], &[], true).unwrap();
        assert_eq!(skipped.iter().map(|s| (s.step, s.id.as_str())).collect::<Vec<_>>(), [(0, COMMAND)], "{key}: the step is listed");
    }
}
