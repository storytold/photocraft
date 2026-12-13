use super::*;
use craft::cms::ProfileClass;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("edit.colorSettings", json!({"workingRgb": "display-p3"})).unwrap();
    app.run("file.new", json!({"width": 4, "height": 4, "depth": 8})).unwrap();
    app.run("edit.assignProfile", json!({"profile": "none"})).unwrap();
    let h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn doc_mode(h: &H) -> ColorMode {
    h.state().session.active().unwrap().doc.mode
}

#[test]
fn source_profile_follows_document_and_controls_stay_in_their_groups() {
    let mut h = harness();
    let id = super::super::open(h.state_mut(), CONVERT_PROFILE).unwrap();
    h.run_steps(4);

    let frame = |label| {
        h.query_all_by_role(Role::Group)
            .find(|node| node.accesskit_node().label().as_deref() == Some(label))
            .unwrap_or_else(|| panic!("missing {label} group"))
            .rect()
    };
    let source = frame("Source Space");
    let destination = frame("Destination Space");
    let options = frame("Conversion Options");
    let profile = h.get_by_role_and_label(Role::ComboBox, "Profile").rect();
    let intent = h.get_by_role_and_label(Role::ComboBox, "Intent").rect();
    assert!(source.bottom() <= destination.top() && destination.bottom() <= options.top());
    assert!(destination.contains_rect(profile) && options.contains_rect(intent));
    let working_rgb = Builtin::DisplayP3.description();
    let source_shows = |h: &H, name: &str| {
        h.query_all_by_role(Role::Label)
            .any(|node| node.accesskit_node().value().as_deref() == Some(name) || node.accesskit_node().label().as_deref() == Some(name))
    };
    assert!(source_shows(&h, working_rgb), "untagged RGB uses the working space");

    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    let preview = h.get_by_role_and_label(Role::CheckBox, "Preview").rect();
    assert!(ok.left() >= destination.right() && ok.bottom() <= cancel.top());
    assert!(preview.left() >= destination.right());
    assert!(h.get_by_role_and_label(Role::Button, "Advanced").accesskit_node().is_disabled());
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);

    h.state_mut().run("image.mode.lab", json!({})).unwrap();
    super::super::open(h.state_mut(), CONVERT_PROFILE).unwrap();
    h.run_steps(4);
    assert!(source_shows(&h, "Lab Color"));
}

#[test]
fn enter_converts_using_the_working_id_and_escape_leaves_the_document_alone() {
    let mut h = harness();
    let id = super::super::open(h.state_mut(), CONVERT_PROFILE).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "profile", json!("working-cmyk")).unwrap();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().is_previewing());
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(doc_mode(&h), ColorMode::Rgb);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());

    let id = super::super::open(h.state_mut(), CONVERT_PROFILE).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "profile", json!("working-cmyk")).unwrap();
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(doc_mode(&h), ColorMode::Cmyk);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn legacy_working_destination_tracks_the_source_mode_in_saved_values_and_control_requests() {
    let mut h = harness();
    h.state_mut().run("image.mode.cmyk", json!({})).unwrap();
    let mut saved = DialogFields::new();
    saved.set("profile", "working".to_owned());
    let key = SaveKey::named(crate::dialogs::params::memory_scope(CONVERT_PROFILE));
    craft::ui::runtime::memory::set_saved_value::<Option<DialogFields>>(&h.ctx, &key, Some(saved));
    let id = super::super::open(h.state_mut(), CONVERT_PROFILE).unwrap();
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(dialog.fields().text("profile"), Some("working-cmyk"));

    let requests = crate::control::dialogs::map_request(h.state(), id, "profile", json!("working"));
    assert_eq!(requests, [("profile".to_owned(), json!("working-cmyk"))]);

    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    craft::ui::runtime::memory::set_saved_value::<Option<DialogFields>>(&ctx, &key, None);
    let recorded = crate::actions::open_recorded_editor(h.state_mut(), CONVERT_PROFILE, &json!({"profile": "working"})).unwrap();
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(recorded).unwrap();
    assert_eq!(dialog.fields().text("profile"), Some("working-cmyk"));
}

#[test]
fn alt_p_controls_preview_without_submitting_the_dialog() {
    let mut h = harness();
    let id = super::super::open(h.state_mut(), CONVERT_PROFILE).unwrap();
    h.run_steps(4);
    let preview = |h: &H| h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().is_previewing();
    assert!(preview(&h));

    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::Button, "Cancel").rect().is_positive());
    assert!(h.query_by_label("Reset").is_none());
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::P);
    h.run_steps(3);
    assert!(!preview(&h));

    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::P);
    h.run_steps(3);
    assert!(preview(&h));
    assert_eq!(doc_mode(&h), ColorMode::Rgb);
}

#[test]
fn mixed_installed_profiles_stay_in_model_groups_with_real_names() {
    let installed = [
        ("z.icc", "Zebra RGB", ColorSpace::Rgb, ProfileClass::Display),
        ("gray.icc", "Photo Paper Gray", ColorSpace::Gray, ProfileClass::Output),
        ("link.icc", "RGB Device Link", ColorSpace::Rgb, ProfileClass::DeviceLink),
        ("cmyk.icc", "Offset Press", ColorSpace::Cmyk, ProfileClass::Output),
        ("a.icc", "Amber RGB", ColorSpace::Rgb, ProfileClass::Display),
        ("scan.icc", "Film Scanner", ColorSpace::Rgb, ProfileClass::Input),
    ]
    .map(|(path, description, color_space, class)| InstalledProfile { path: path.into(), description: description.into(), class, color_space });
    let working = ["Working RGB", "Working CMYK", "Working Gray"].map(Label::from);
    let ParamKind::Choice { options, .. } = destination(Some("srgb".to_owned()), &working, &installed).kind else {
        panic!("expected a destination list");
    };
    let pos = |id| options.iter().position(|(option, _)| option == id).unwrap();
    assert!(pos(Builtin::CoatedFogra39.id()) < pos("a.icc"));
    assert!(pos("a.icc") < pos("scan.icc") && pos("scan.icc") < pos("z.icc"));
    assert!(pos("z.icc") < pos("cmyk.icc") && pos("cmyk.icc") < pos("gray.icc"));
    assert_eq!(options[pos("a.icc")].1.as_str(), installed[4].description);
    assert_eq!(options[pos(Builtin::CoatedFogra39.id())].1.as_str(), Builtin::CoatedFogra39.description());
    assert!(options.iter().all(|(id, _)| id != "link.icc"));
}
