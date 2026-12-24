//! Render Video in a session limited to a write folder.

use photocraft_automation::{AuthorizedWorkspace, Headless};
use serde_json::{Value, json};

const RENDER_VIDEO: &str = "file.export.renderVideo";

fn listed(headless: &mut Headless) -> Value {
    let commands = headless.command_run("command.list", json!({})).unwrap();
    commands.as_array().unwrap().iter().find(|c| c["id"] == RENDER_VIDEO).unwrap().clone()
}

/// #26991: a document with only its Background is refused with the reason the command list and a
/// trusted session give, and nothing is written. With a layer the frames are written.
#[test]
fn a_command_listed_as_disabled_does_not_render() {
    let root = tempfile::tempdir().unwrap();
    let mut headless = Headless::with_workspace(AuthorizedWorkspace::new(None, Some(root.path())).unwrap());
    let mut trusted = Headless::trusted_local();
    for session in [&mut headless, &mut trusted] {
        session.command_run("file.new", json!({"width": 8, "height": 6, "background": "white"})).unwrap();
    }
    assert_eq!(listed(&mut headless)["enabled"], false);

    let refused = headless.command_run(RENDER_VIDEO, json!({"dir": "frames"})).unwrap_err();
    let elsewhere = tempfile::tempdir().unwrap();
    let expected = trusted.command_run(RENDER_VIDEO, json!({"dir": elsewhere.path().join("frames").to_string_lossy()})).unwrap_err();
    assert_eq!(refused.to_string(), expected.to_string());
    assert_eq!(std::mem::discriminant(&refused), std::mem::discriminant(&expected), "the same kind of error");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0, "nothing is written");

    headless.command_run("layer.new.layer", json!({})).unwrap();
    assert_eq!(listed(&mut headless)["enabled"], true);
    let rendered = headless.command_run(RENDER_VIDEO, json!({"dir": "frames"})).unwrap();
    let written = std::fs::read_dir(root.path().join("frames")).unwrap().count();
    assert!(written > 0, "{rendered}");
}
