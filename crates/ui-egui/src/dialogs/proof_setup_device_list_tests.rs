//! #27936: View › Proof Setup › Custom…'s profile menu starts with Working CMYK, Working Gray and
//! Document Profile, each naming the profile it stands for now, then lists the RGB, CMYK and Gray
//! profiles by description in separate groups: never an internal id, and never the Lab profile.

use craft::cms::{Builtin, ColorSpace, ProfileClass};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog, Param, ParamKind};
use craft::ui::runtime::env::Label;
use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::installed_profiles::InstalledProfile;
use serde_json::json;

use super::filter_dialog::{self, rows};
use crate::PhotocraftApp;

const PROOF: &str = "view.proofSetup";

fn app(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": mode})).unwrap();
    app
}

/// The dialog's profile row, as it opens on the active document.
fn profile_row(app: &mut PhotocraftApp) -> Param {
    let spec = photocraft_engine::commands::find(PROOF).unwrap().params;
    filter_dialog::params(app, PROOF, spec).into_iter().find(|p| p.key == "profile").expect("a profile row")
}

fn options(row: &Param) -> Vec<(String, String)> {
    let ParamKind::Choice { options, .. } = &row.kind else { panic!("a menu") };
    options.iter().map(|(id, label)| (id.clone(), label.as_str().to_owned())).collect()
}

/// Whether the menu draws a separator before entry `index`: adding one there changes nothing.
fn separated_before(row: &Param, index: usize) -> bool {
    row.clone().separated_at(index) == *row
}

/// The description of the profile the command proofs to with `profile`.
fn proofed_to(app: &mut PhotocraftApp, profile: &str) -> String {
    app.run(PROOF, json!({"profile": profile})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    app.session.color().proof(doc).setup.profile.description.clone()
}

fn leading(app: &mut PhotocraftApp) -> Vec<String> {
    options(&profile_row(app)).into_iter().take(3).map(|(_, label)| label).collect()
}

#[test]
fn the_first_entries_name_what_they_proof_to_and_follow_color_settings_and_the_document() {
    let mut app = app("rgb");
    let row = profile_row(&mut app);
    let listed = options(&row);
    assert_eq!(listed.iter().take(3).map(|(id, _)| id.as_str()).collect::<Vec<_>>(), rows::PROOF_LEADING);
    assert!(!listed.iter().any(|(id, _)| id.starts_with("working-rgb")), "no Working RGB entry");
    assert!(separated_before(&row, 3), "the first three are a group of their own");
    for ((id, label), caption) in listed.iter().zip(["Working CMYK - ", "Working Gray - ", "Document Profile - "]) {
        let name = proofed_to(&mut app, id);
        assert_eq!(*label, format!("{caption}{name}"), "{id} names the profile it proofs to");
    }

    let before = leading(&mut app);
    app.run("edit.colorSettings", json!({"workingCmyk": "coated-fogra39", "workingGray": "sgray"})).unwrap();
    let after = leading(&mut app);
    assert!(after[0] != before[0] && after[0].ends_with(Builtin::CoatedFogra39.description()), "{after:?}");
    assert!(after[1] != before[1] && after[1].ends_with(Builtin::SGray.description()), "{after:?}");
    assert_eq!(after[2], before[2], "Document Profile follows the document, not Color Settings");

    let mut cmyk = self::app("cmyk");
    assert_ne!(leading(&mut cmyk)[2], before[2], "a CMYK document names its own profile");
}

#[test]
fn a_working_space_set_to_a_file_is_named_without_reading_it() {
    let mut app = app("rgb");
    let dir = std::env::temp_dir().join(format!("photocraft-proof-working-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Studio Press.icc");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    app.run("edit.colorSettings", json!({"workingCmyk": file.to_str().unwrap()})).unwrap();
    // The file is outside every profile folder, so only reading it would give its description.
    let first = leading(&mut app).remove(0);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(first.ends_with("Studio Press"), "{first}");
    assert!(!first.contains(Builtin::CoatedFogra39.description()), "{first}");
}

#[test]
fn a_working_space_file_that_is_gone_is_named_after_the_profile_used_instead() {
    let mut app = app("rgb");
    let dir = std::env::temp_dir().join(format!("photocraft-proof-working-gone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Studio Press.icc");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    app.run("edit.colorSettings", json!({"workingCmyk": file.to_str().unwrap()})).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let first = leading(&mut app).remove(0);
    let used = app.session.color().working(photocraft_color::ColorMode::Cmyk).description.clone();
    assert!(!first.contains("Studio Press"), "{first}");
    assert!(first.ends_with(&used), "{first} names {used}");
}

#[test]
fn the_other_entries_are_descriptions_in_rgb_cmyk_and_gray_groups_built_in_then_installed() {
    let installed =
        |path: &str, description: &str, class, color_space| InstalledProfile { path: path.into(), description: description.into(), class, color_space };
    let installed = [
        installed("/p/press.icc", "Press CMYK", ProfileClass::Output, ColorSpace::Cmyk),
        installed("/p/zeta.icc", "zeta monitor", ProfileClass::Display, ColorSpace::Rgb),
        installed("/p/alpha.icc", "Alpha scanner", ProfileClass::Input, ColorSpace::Rgb),
        installed("/p/gray.icc", "Newsprint Gray", ProfileClass::Output, ColorSpace::Gray),
        installed("/p/link.icc", "A device link", ProfileClass::DeviceLink, ColorSpace::Rgb),
    ];
    let leading = rows::PROOF_LEADING.map(|id| (id.to_owned(), Label::from(id.to_uppercase()))).to_vec();
    let blank = Param::new("profile", "Profile", ParamKind::choice(Vec::new(), Some("working-cmyk".into())));
    let row = rows::proof_profile_row(blank, leading, None, &installed);
    let listed = options(&row);

    // The colour space of each entry after the leading three, and where a group starts.
    let space_of = |id: &str| {
        Builtin::from_id(id).map(|b| (b.profile().color_space, false)).or_else(|| installed.iter().find(|i| i.path == id).map(|i| (i.color_space, true)))
    };
    let groups: Vec<_> = listed[3..].iter().map(|(id, _)| space_of(id).unwrap_or_else(|| panic!("{id} is a profile"))).collect();
    let mut order = groups.clone();
    order.dedup();
    let rgb_cmyk_gray = [ColorSpace::Rgb, ColorSpace::Cmyk, ColorSpace::Gray];
    let expected: Vec<_> = [false, true].into_iter().flat_map(|from_file| rgb_cmyk_gray.map(|space| (space, from_file))).collect();
    assert_eq!(order, expected, "built-in RGB, CMYK, Gray, then installed RGB, CMYK, Gray");
    for (i, group) in groups.iter().enumerate() {
        let starts = i == 0 || groups[i - 1] != *group;
        assert_eq!(separated_before(&row, i + 3), starts, "separator before {:?}", listed[i + 3]);
    }

    for (id, label) in &listed[3..] {
        assert_ne!(id, label, "{id} is shown by its description");
    }
    let ids: Vec<&str> = listed.iter().map(|(id, _)| id.as_str()).collect();
    for b in Builtin::ALL {
        assert_eq!(ids.contains(&b.id()), b != Builtin::LabD50, "{}", b.id());
    }
    assert!(!ids.contains(&"/p/link.icc"), "a device link is not a proof profile");
    let alpha = ids.iter().position(|id| *id == "/p/alpha.icc").unwrap();
    assert_eq!(ids[alpha + 1], "/p/zeta.icc", "installed profiles are in order of description, ignoring case");
}

/// The dialog open on the active document, and its `profile` value.
fn open(app: &mut PhotocraftApp) -> (DialogId, String) {
    let id = filter_dialog::open(app, PROOF).unwrap();
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    (id, fields.text("profile").unwrap().to_owned())
}

#[test]
fn a_setup_on_a_profile_the_groups_leave_out_opens_on_it_and_ok_keeps_it() {
    let mut app = app("rgb");
    let doc = app.session.active().unwrap().doc.id;
    let listed = options(&profile_row(&mut app)).len();
    app.run(PROOF, json!({"profile": "lab-d50"})).unwrap();
    let row = profile_row(&mut app);
    assert_eq!(options(&row).last(), Some(&("lab-d50".to_owned(), Builtin::LabD50.description().to_owned())));
    assert!(separated_before(&row, listed), "kept apart from the groups");
    let (id, profile) = open(&mut app);
    assert_eq!(profile, "lab-d50");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.color().proof(doc).setup.name, "lab-d50");

    // Another spelling of a listed entry opens on that entry, without a second one.
    for (given, listed_as) in [("workingGray", "working-gray"), ("SRGB", "srgb"), ("working", "working-cmyk"), ("default", "working-cmyk")] {
        app.run(PROOF, json!({"profile": given})).unwrap();
        assert_eq!(options(&profile_row(&mut app)).len(), listed, "{given}");
        let (id, profile) = open(&mut app);
        assert_eq!(profile, listed_as);
        app.framework.dialogs.cancel_by_id(&ctx, id);
    }
}

#[test]
fn a_setup_on_a_profile_file_that_is_gone_stays_listed_after_a_refresh_and_ok_keeps_it() {
    let mut app = app("rgb");
    let doc = app.session.active().unwrap().doc.id;
    let dir = std::env::temp_dir().join(format!("photocraft-proof-gone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Gone Press.icc");
    std::fs::write(&file, Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
    let path = file.to_str().unwrap().to_owned();
    app.run(PROOF, json!({"profile": path})).unwrap();
    let proofed = app.session.color().proof(doc).setup.profile.description.clone();
    std::fs::remove_dir_all(&dir).unwrap();

    // Load… while the dialog is open rebuilds the menu from the installed profiles.
    let spec = photocraft_engine::commands::find(PROOF).unwrap().params;
    let mut params = filter_dialog::params(&mut app, PROOF, spec);
    rows::refresh_installed(PROOF, &mut params, Some((&path, &Label::from(proofed.clone()))));
    let row = params.iter().find(|p| p.key == "profile").unwrap();
    assert_eq!(options(row).last().map(|(id, _)| id.as_str()), Some(path.as_str()), "the setup's file stays listed");

    // OK with another intent and the profile as it opened: what the dialog submits.
    let (id, profile) = open(&mut app);
    assert_eq!(profile, path);
    let mut fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, id);
    let was = app.session.color().proof(doc).setup.intent;
    let intent = if was.id() == "perceptual" { "saturation" } else { "perceptual" };
    fields.set("intent", intent.to_owned());
    app.run(PROOF, filter_dialog::command_params(PROOF, &fields)).expect("OK keeps a setup on a file that is gone");
    let setup = app.session.color().proof(doc).setup;
    assert_eq!((setup.name.as_str(), setup.profile.description.as_str()), (path.as_str(), proofed.as_str()), "the profile stays");
    assert_ne!(setup.intent, was, "the other settings change");
}

#[test]
fn a_setup_on_a_profile_no_group_lists_is_named_by_the_profile_it_proofs_to() {
    let mut app = app("rgb");
    let doc = app.session.active().unwrap().doc.id;
    let dir = std::env::temp_dir().join(format!("photocraft-proof-unlisted-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("press-v2.icc");
    std::fs::write(&file, Builtin::CoatedFogra39.profile().to_bytes().as_slice()).unwrap();
    let path = file.to_str().unwrap().to_owned();
    let setups = [(path.as_str(), false), ("working-rgb", true), ("workingRgb", true)];
    for (setup, working) in setups {
        app.run(PROOF, json!({"profile": setup})).unwrap();
        let proofed = app.session.color().proof(doc).setup.profile.description.clone();
        let spec = photocraft_engine::commands::find(PROOF).unwrap().params;
        let params = filter_dialog::params(&mut app, PROOF, spec);
        let row = params.iter().find(|p| p.key == "profile").unwrap();
        let (id, label) = options(row).pop().unwrap();
        assert_eq!(id, setup, "the setup's own profile is listed last");
        assert!(label.ends_with(&proofed) && label != setup, "{setup} reads {label}, not its id or path");
        assert_eq!(label.contains("Working RGB"), working, "{label}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_refresh_keeps_the_setups_own_profile_and_drops_another_whose_file_is_gone() {
    let installed = |path: &str, description: &str, color_space| InstalledProfile {
        path: path.into(),
        description: description.into(),
        class: ProfileClass::Output,
        color_space,
    };
    // The setup's press profile is listed among the installed CMYK ones, with a Gray one after it.
    let listed_at_open = [installed("/gone/press.icc", "Press CMYK", ColorSpace::Cmyk), installed("/gone/news.icc", "Newsprint Gray", ColorSpace::Gray)];
    let leading = rows::PROOF_LEADING.map(|id| (id.to_owned(), Label::from(id.to_uppercase()))).to_vec();
    let blank = Param::new("profile", "Profile", ParamKind::choice(Vec::new(), Some("working-cmyk".into())));
    let opened = rows::proof_profile_row(blank, leading, None, &listed_at_open);
    assert_eq!(options(&opened).last().map(|(id, _)| id.as_str()), Some("/gone/news.icc"));

    // Load… finds neither file in the Profiles folder any more.
    for (setup, kept) in [("/gone/press.icc", Some("/gone/press.icc")), ("srgb", None)] {
        let mut params = vec![opened.clone()];
        rows::refresh_installed(PROOF, &mut params, Some((setup, &Label::from("Press CMYK"))));
        let ids: Vec<String> = options(&params[0]).into_iter().map(|(id, _)| id).collect();
        assert!(!ids.iter().any(|id| id == "/gone/news.icc"), "on {setup}: another profile that is gone is dropped");
        assert_eq!(ids.iter().any(|id| id == "/gone/press.icc"), kept.is_some(), "on {setup}: the setup's own file stays listed");
        assert!(ids.iter().any(|id| id == "srgb"), "the built-ins stay");
    }
}

#[test]
fn ok_after_another_document_became_active_is_refused_and_changes_neither() {
    let mut app = app("rgb");
    let opening = app.session.active().unwrap().doc.id;
    app.run(PROOF, json!({"profile": "lab-d50"})).unwrap();
    let (id, _) = open(&mut app);
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb"})).unwrap();
    let other = app.session.active().unwrap().doc.id;
    let other_before = app.session.color().proof(other).setup;
    let ctx = app.ctx().clone();
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "OK on another document is refused");
    assert_eq!(app.session.color().proof(other).setup.name, other_before.name, "the other document's setup is untouched");
    assert!(!app.framework.dialogs.is_empty(), "the dialog stays open");

    app.session.set_active(0);
    assert_eq!(app.session.active().unwrap().doc.id, opening);
    crate::dialogs::confirm(&mut app, &ctx, id).expect("OK on the opening document");
    assert_eq!(app.session.color().proof(opening).setup.name, "lab-d50");
}

#[test]
fn a_reopened_dialog_keeps_its_opening_document() {
    let mut app = app("rgb");
    let ctx = app.ctx().clone();
    let first = app.session.active().unwrap().doc.id;
    let (_, _) = open(&mut app);
    // Opened again on another document, it replaces the first; the first's cancellation is drained afterwards.
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb"})).unwrap();
    let second = app.session.active().unwrap().doc.id;
    let (id, _) = open(&mut app);
    crate::dialogs::take_results(&mut app, &ctx);
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap();
    dialog.set_field("profile", FieldValue::Text("lab-d50".into()));

    app.session.set_active(0);
    assert_eq!(app.session.active().unwrap().doc.id, first);
    let first_before = app.session.color().proof(first).setup.name;
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "OK on the first dialog's document is refused");
    assert_eq!(app.session.color().proof(first).setup.name, first_before, "the first document's setup is untouched");

    app.session.set_active(1);
    assert_eq!(app.session.active().unwrap().doc.id, second);
    crate::dialogs::confirm(&mut app, &ctx, id).expect("OK on the replacement's document");
    assert_eq!(app.session.color().proof(second).setup.name, "lab-d50");
}

#[test]
fn a_simulated_proof_on_a_profile_file_that_is_gone_still_takes_ok() {
    let mut app = app("rgb");
    let doc = app.session.active().unwrap().doc.id;
    let dir = std::env::temp_dir().join(format!("photocraft-proof-gone-kind-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Gone Press.icc");
    std::fs::write(&file, Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
    let path = file.to_str().unwrap().to_owned();
    app.run(PROOF, json!({"profile": path})).unwrap();
    let proofed = app.session.color().proof(doc).setup.profile.description.clone();
    std::fs::remove_dir_all(&dir).unwrap();

    for kind in ["colorBlindnessProtanopia", "legacyMacintoshRgb"] {
        app.run(&format!("{PROOF}.{kind}"), json!({})).unwrap();
        let (id, profile) = open(&mut app);
        assert_eq!(profile, path, "{kind}: the dialog opens on the setup's file");
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap_or_else(|e| panic!("{kind}: OK keeps the setup: {e}"));
        let setup = app.session.color().proof(doc).setup;
        assert_eq!(setup.profile.description, proofed, "{kind}: the profile stays");
        assert_eq!(setup.kind, photocraft_engine::proof_sim::ProofKind::Profile, "{kind}: OK proofs to the profile again");
    }
}
