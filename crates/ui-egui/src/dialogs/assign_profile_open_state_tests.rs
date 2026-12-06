//! #14233: Edit › Assign Profile opens on the document's own profile, not on the profile last confirmed in another
//! document, so OK right after opening keeps the document's profile.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use photocraft_engine::color_cmds::ColorExt as _;

use super::filter_dialog::open;
use crate::PhotocraftApp;

fn app_with(mode: Option<&str>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    new_document(&mut app, mode);
    app
}

fn new_document(app: &mut PhotocraftApp, mode: Option<&str>) {
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    if let Some(mode) = mode {
        app.run(mode, json!({})).unwrap();
    }
}

/// The profile entry the dialog opens on.
fn opens_on(app: &mut PhotocraftApp) -> (craft::ui::dialog::DialogId, String) {
    let id = open(app, "edit.assignProfile").expect("Assign Profile opens");
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog");
    (id, dialog.fields().text("profile").expect("a profile choice").to_owned())
}

fn tag(app: &PhotocraftApp) -> Option<std::sync::Arc<Vec<u8>>> {
    app.session.active().unwrap().doc.icc_profile.clone()
}

fn confirm(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).expect("OK");
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

/// A tagged document opens on its own profile in every colour model, and OK right away keeps the tag.
#[test]
fn a_tagged_document_opens_on_its_own_profile() {
    for (mode, profile) in [(None, "adobe-rgb-compat"), (Some("image.mode.cmyk"), "coated-cmyk"), (Some("image.mode.grayscale"), "sgray")] {
        let mut app = app_with(mode);
        app.run("edit.assignProfile", json!({"profile": profile})).unwrap();
        let before = tag(&app);
        let (id, shown) = opens_on(&mut app);
        let resolved = app.session.color().resolve(&shown, Some(&app.session.active().unwrap().doc), None).unwrap();
        let own = app.session.color().resolve(profile, None, Some(app.session.active().unwrap().doc.mode)).unwrap();
        assert_eq!(resolved.description, own.description, "{mode:?}: opens on {shown}");
        confirm(&mut app, id);
        let after = tag(&app);
        assert_eq!(
            photocraft_engine::color_cmds::profile_from_bytes(after.as_ref().unwrap()).unwrap().description,
            photocraft_engine::color_cmds::profile_from_bytes(before.as_ref().unwrap()).unwrap().description,
            "{mode:?}: OK at once keeps the profile"
        );
    }
}

/// A profile confirmed in one document does not decide what the next document opens on.
#[test]
fn a_profile_confirmed_elsewhere_does_not_decide_the_next_opening() {
    let mut app = app_with(None);
    let (id, _) = opens_on(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "profile", json!("adobe-rgb-compat")).unwrap();
    confirm(&mut app, id);
    // A second document, tagged with another profile, and an untagged one.
    new_document(&mut app, None);
    app.run("edit.assignProfile", json!({"profile": "display-p3"})).unwrap();
    let (id, shown) = opens_on(&mut app);
    assert_ne!(shown, "adobe-rgb-compat", "the last OK is not the document's profile");
    let p3 = app.session.color().resolve("display-p3", None, None).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    assert_eq!(app.session.color().resolve(&shown, Some(&doc), None).unwrap().description, p3.description);
    app.framework.dialogs.cancel_by_id(&ctx, id);
    new_document(&mut app, None);
    app.run("edit.assignProfile", json!({"profile": "none"})).unwrap();
    assert!(tag(&app).is_none());
    let (_, shown) = opens_on(&mut app);
    assert_eq!(shown, "none", "an untagged document opens on Don't Color Manage");
}

/// A document tagged with the working space opens on the working-space choice.
#[test]
fn a_document_tagged_with_the_working_space_opens_on_working() {
    let mut app = app_with(None);
    app.run("edit.assignProfile", json!({"profile": "working"})).unwrap();
    assert!(tag(&app).is_some());
    let (_, shown): (_, String) = opens_on(&mut app);
    assert_eq!(Value::from(shown), json!("working"));
}
