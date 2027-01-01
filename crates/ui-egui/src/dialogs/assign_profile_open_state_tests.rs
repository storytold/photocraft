//! #14233: Edit › Assign Profile opens on the document's own profile, not on the profile last confirmed in another
//! document, so OK right after opening keeps the document's profile.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use photocraft_engine::actions_cmds::ActionsExt as _;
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

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// Presses OK and checks that the command ran: one more History state, Assign Profile.
fn confirm(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId) {
    let before = history(app).len();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).expect("OK");
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
    let after = history(app);
    assert_eq!(after.len(), before + 1, "OK ran the command: {after:?}");
    assert_eq!(after.last().map(String::as_str), Some("Assign Profile"));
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

/// An Indexed document takes the RGB profiles: it opens on the working space when tagged with it, else
/// on its own profile, and OK right away keeps the tag.
#[test]
fn an_indexed_document_opens_on_its_own_profile() {
    for profile in ["working", "adobe-rgb-compat"] {
        let mut app = app_with(None);
        app.run("image.mode.indexedColor", json!({})).unwrap();
        app.run("edit.assignProfile", json!({"profile": profile})).unwrap();
        let before = tag(&app).expect("tagged");
        let (id, shown) = opens_on(&mut app);
        if profile == "working" {
            assert_eq!(shown, "working", "tagged with the working RGB");
        } else {
            let doc = app.session.active().unwrap().doc.clone();
            let own = app.session.color().resolve(profile, None, None).unwrap();
            assert_eq!(app.session.color().resolve(&shown, Some(&doc), None).unwrap().description, own.description, "opens on {shown}");
        }
        confirm(&mut app, id);
        let after = tag(&app).expect("still tagged");
        assert_eq!(
            photocraft_engine::color_cmds::profile_from_bytes(&after).unwrap().description,
            photocraft_engine::color_cmds::profile_from_bytes(&before).unwrap().description,
            "{profile}: OK at once keeps the profile"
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

/// The choice the dialog opened on is its document's own: OK after another document became active refuses,
/// so `none` from an untagged document does not clear the tag of the one now in front.
#[test]
fn ok_after_another_document_became_active_is_refused() {
    let mut app = app_with(None);
    app.run("edit.assignProfile", json!({"profile": "none"})).unwrap();
    let (id, shown) = opens_on(&mut app);
    assert_eq!(shown, "none");
    new_document(&mut app, None);
    app.run("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    let before = tag(&app);
    assert!(before.is_some());
    let steps = history(&app);
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(&mut app, ui));
    }
    assert_eq!(tag(&app), before, "the active document keeps its profile");
    assert_eq!(history(&app), steps, "nothing ran on it");
}

/// Presses OK and runs what it asks for, whether or not it is refused.
fn confirm_unchecked(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId) {
    let ctx = app.ctx().clone();
    let _ = crate::dialogs::confirm(app, &ctx, id);
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

/// A tag the dialog cannot read (corrupt bytes, or a profile of another colour space) is still the document's profile:
/// the dialog opens on an entry for it, and OK right away keeps the bytes instead of removing them.
#[test]
fn a_tag_that_cannot_be_read_is_kept_by_ok() {
    let corrupt = std::sync::Arc::new(b"not an icc profile".to_vec());
    let other_space = app_with(None).session.color().resolve("coated-cmyk", None, None).unwrap().to_bytes();
    for bytes in [corrupt, other_space] {
        let mut app = app_with(None);
        std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).icc_profile = Some(bytes.clone());
        let (id, shown) = opens_on(&mut app);
        assert_ne!(shown, "none", "a tag is not the absence of one");
        confirm(&mut app, id);
        assert_eq!(tag(&app), Some(bytes), "OK at once keeps the tag as it is");
    }
}

/// The form of an untagged document holds `none`, which is no choice to remove a tag assigned since: OK refuses
/// then, while an entry the user picked is theirs and still applies.
#[test]
fn ok_after_the_documents_tag_changed_is_refused_unless_the_choice_was_changed() {
    let mut app = app_with(None);
    app.run("edit.assignProfile", json!({"profile": "none"})).unwrap();
    let (id, shown) = opens_on(&mut app);
    assert_eq!(shown, "none");
    app.run("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    let assigned = tag(&app);
    assert!(assigned.is_some());
    let steps = history(&app);
    confirm_unchecked(&mut app, id);
    assert_eq!(tag(&app), assigned, "the newer tag stays");
    assert_eq!(history(&app), steps, "nothing ran");
    // A form the user changed is their choice.
    let ctx = app.ctx().clone();
    if let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) {
        assert_eq!(dialog.fields().text("profile"), Some("none"));
        app.framework.dialogs.set_json_field(&ctx, id, "profile", json!("display-p3")).unwrap();
        confirm(&mut app, id);
        assert_ne!(tag(&app), assigned, "the chosen profile was assigned");
    } else {
        app.framework.dialogs.cancel_by_id(&ctx, id);
        panic!("a refused OK keeps the dialog open");
    }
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

/// The entry the dialog opened on stands for the document's tag: when Color Settings changes the working space
/// while the dialog is open, OK on the untouched `working` entry would replace the tag, so it refuses.
#[test]
fn ok_on_working_after_the_working_space_changed_is_refused() {
    let mut app = app_with(None);
    app.run("edit.assignProfile", json!({"profile": "working"})).unwrap();
    let before = tag(&app);
    let (id, shown) = opens_on(&mut app);
    assert_eq!(shown, "working");
    app.run("edit.colorSettings", json!({"workingRgb": "display-p3"})).unwrap();
    let steps = history(&app);
    confirm_unchecked(&mut app, id);
    assert_eq!(tag(&app), before, "the document keeps its profile");
    assert_eq!(history(&app), steps, "nothing ran");
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "a refused OK keeps the dialog open");
    app.framework.dialogs.cancel_by_id(&ctx, id);
}

/// Documents the specification does not cover (32-bit Gray, Duotone) keep opening on the choice
/// last confirmed on one of them, as they did before. An OK on a measured document does not erase it, and a profile
/// picked there does not replace it: that pick is in the dialog's per-model memory (#14234), which 32-bit Gray reads.
#[test]
fn documents_outside_the_specification_keep_the_remembered_choice() {
    let mut app = app_with(Some("image.mode.grayscale"));
    let ctx = app.ctx().clone();
    app.run("image.mode.bits32", json!({})).unwrap();
    let (id, _) = opens_on(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, "profile", json!("sgray")).unwrap();
    confirm(&mut app, id);
    let others = |app: &mut PhotocraftApp, bits32: &str, duotone: &str, why: &str| {
        for (mode, expected) in [("image.mode.bits32", bits32), ("image.mode.duotone", duotone)] {
            new_document(app, Some("image.mode.grayscale"));
            if mode == "image.mode.duotone" {
                app.run(mode, json!({"type": "duotone", "inks": [{"name": "Black"}, {"name": "Orange", "color": "#ff8000"}]})).unwrap();
            } else {
                app.run(mode, json!({})).unwrap();
            }
            let (id, shown) = opens_on(app);
            assert_eq!(shown, expected, "{mode}: {why}");
            app.framework.dialogs.cancel_by_id(&ctx, id);
        }
    };
    // An OK that keeps the opening choice of a measured document remembers nothing for the others.
    new_document(&mut app, Some("image.mode.grayscale"));
    let (id, _) = opens_on(&mut app);
    confirm(&mut app, id);
    others(&mut app, "sgray", "sgray", "opens on the choice last confirmed on such a document");
    // A profile picked on a measured Gray document is that model's pick, which 32-bit Gray opens on; Duotone keeps its choice.
    new_document(&mut app, Some("image.mode.grayscale"));
    let (id, _) = opens_on(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, "profile", json!("dot-gain-20-compat")).unwrap();
    confirm(&mut app, id);
    others(&mut app, "dot-gain-20-compat", "sgray", "a pick on a measured Gray document is not Duotone's choice");
    // A pick on an RGB document leaves both alone.
    new_document(&mut app, None);
    let (id, _) = opens_on(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, "profile", json!("adobe-rgb-compat")).unwrap();
    confirm(&mut app, id);
    others(&mut app, "dot-gain-20-compat", "sgray", "an RGB pick leaves the choices of the other models alone");
}

/// An sRGB tag with another creation date has the description and colours of the entry the dialog opens on, but other
/// bytes: OK at once keeps the whole tag, not the listed profile's bytes, and adds one History state.
#[test]
fn ok_at_once_keeps_a_tag_with_the_same_colours_and_other_header_bytes() {
    for working_is_srgb in [true, false] {
        let mut app = app_with(None);
        if !working_is_srgb {
            app.run("edit.colorSettings", json!({"workingRgb": "display-p3"})).unwrap();
        }
        let srgb = app.session.color().resolve("srgb", None, None).unwrap().to_bytes();
        let mut other = srgb.to_vec();
        // The header's creation date (bytes 24 to 35): not part of the colours.
        other[24..36].copy_from_slice(&[0x07, 0xd0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_ne!(other.as_slice(), srgb.as_slice());
        std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).icc_profile = Some(std::sync::Arc::new(other.clone()));
        let (id, shown) = opens_on(&mut app);
        assert!(!matches!(shown.as_str(), "none" | "embedded"), "opens on a matching entry: {shown}");
        confirm(&mut app, id);
        assert_eq!(tag(&app).as_deref(), Some(&other), "working is sRGB: {working_is_srgb}: the complete tag is kept");
    }
}

/// OK at once while an action is recorded keeps the tag's own bytes, and the recorded step names the listed profile the
/// dialog showed, not `embedded`: played on another document it assigns that profile instead of failing on an untagged
/// one or keeping another document's tag.
#[test]
fn ok_at_once_records_the_listed_profile() {
    let mut app = app_with(None);
    app.run("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    app.run("actions.record", json!({"name": "Assign"})).unwrap();
    let before = tag(&app);
    let (id, shown) = opens_on(&mut app);
    assert!(!matches!(shown.as_str(), "none" | "embedded"), "opens on a matching entry: {shown}");
    confirm(&mut app, id);
    app.run("actions.stop", json!({})).unwrap();
    assert_eq!(tag(&app), before, "the tag's bytes are kept");
    let steps = app.session.actions().list.action(0).unwrap().steps.clone();
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0].command, "edit.assignProfile");
    assert_eq!(steps[0].params["profile"], json!(shown), "the step names the profile the dialog showed");
    // Played on an untagged document, the step assigns that profile.
    new_document(&mut app, None);
    app.run("edit.assignProfile", json!({"profile": "none"})).unwrap();
    let played = app.run("actions.play", json!({"action": 0})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let assigned = photocraft_engine::color_cmds::profile_from_bytes(tag(&app).as_ref().expect("tagged")).unwrap();
    let wanted = app.session.color().resolve("adobe-rgb-compat", None, None).unwrap();
    assert_eq!(assigned.description, wanted.description);
}

/// An embedded profile that shares its description with the working space but has other colours is
/// not the working space: it opens on the document's own entry, so OK keeps its colours.
#[test]
fn a_profile_that_only_shares_the_working_description_is_kept() {
    let mut app = app_with(None);
    let working = app.session.color().working(photocraft_doc::ColorMode::Rgb);
    let mut bytes = working.to_bytes().as_ref().clone();
    // Shift the red colorant: same description, other colours.
    let tags = u32::from_be_bytes(bytes[128..132].try_into().unwrap()) as usize;
    let entry = (0..tags).map(|i| 132 + i * 12).find(|&at| &bytes[at..at + 4] == b"rXYZ").expect("rXYZ tag");
    let offset = u32::from_be_bytes(bytes[entry + 4..entry + 8].try_into().unwrap()) as usize;
    bytes[offset + 8 + 2] ^= 0x20;
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).icc_profile = Some(std::sync::Arc::new(bytes.clone()));
    let tagged = photocraft_engine::color_cmds::profile_from_bytes(&tag(&app).unwrap()).unwrap();
    assert_eq!(tagged.description, working.description);
    assert!(!tagged.same_colors(&working), "the fixture differs in colours");
    let (id, shown) = opens_on(&mut app);
    assert_ne!(shown, "working", "a profile with other colours is not the working space");
    confirm(&mut app, id);
    assert_eq!(*tag(&app).unwrap(), bytes, "OK at once keeps the embedded profile");
}
