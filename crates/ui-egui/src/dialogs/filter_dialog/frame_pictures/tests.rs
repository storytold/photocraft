//! #31595 and #31598: Picture Frame's Frame list shows a picture of every design and announces each by its name; the
//! dialog opens on the notched bevel, Angle 10 and Invert off.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog, ParamKind};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_algo::render2::{DEFAULT_FRAME, FRAME_STYLES};
use photocraft_engine::render_cmds::PICTURE_FRAME;
use serde_json::json;

use super::{HEIGHT, PAINTED, WIDTH, picture};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The name a design's id reads as: its words, each with a capital.
fn name_of(id: &str) -> String {
    let mut name = String::new();
    for (k, c) in id.chars().enumerate() {
        if k == 0 {
            name.extend(c.to_uppercase());
        } else {
            if c.is_uppercase() {
                name.push(' ');
            }
            name.push(c);
        }
    }
    name
}

fn open() -> (H, DialogId) {
    PAINTED.with_borrow_mut(Vec::clear);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 72})).unwrap();
    let id = super::super::open(&mut app, PICTURE_FRAME).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

#[test]
fn every_design_has_a_picture_from_the_renderer() {
    let mut seen = Vec::new();
    for id in FRAME_STYLES {
        let image = picture(id).unwrap_or_else(|| panic!("{id} has no picture"));
        assert_eq!(image.size, [WIDTH as usize, HEIGHT as usize], "{id}");
        let drawn = image.pixels.iter().filter(|p| **p != egui::Color32::WHITE).count();
        assert!(drawn > 40, "{id}: only {drawn} pixels differ from the paper");
        assert!(!seen.contains(&image.pixels), "{id} looks like an earlier design");
        seen.push(image.pixels);
    }
    assert!(picture("noSuchDesign").is_none());
}

#[test]
fn the_row_lists_every_design_under_its_own_name() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 72})).unwrap();
    let spec = photocraft_engine::commands::find(PICTURE_FRAME).unwrap();
    let rows = super::super::params(&mut app, PICTURE_FRAME, spec.params);
    let row = rows.into_iter().find(|p| p.key == "frame").expect("a Frame row");
    let ParamKind::Choice { options, default, .. } = row.kind else { panic!("Frame is a menu") };
    let listed: Vec<(String, String)> = options.into_iter().map(|(id, label)| (id, label.as_str().to_owned())).collect();
    let want: Vec<(String, String)> = FRAME_STYLES.iter().map(|id| ((*id).to_owned(), name_of(id))).collect();
    assert_eq!(listed, want);
    assert_eq!(default.as_deref(), Some("bevelNotched"));
    assert_eq!(FRAME_STYLES[DEFAULT_FRAME as usize - 1], "bevelNotched");
}

#[test]
fn the_closed_field_and_the_open_list_show_pictures_and_announce_names() {
    let (mut h, _) = open();
    // Closed: the picture of the chosen design, announced by its name.
    let field = h.get_by_role_and_label(Role::ComboBox, "Frame");
    assert_eq!(field.value().as_deref(), Some("Bevel Notched"));
    assert!(PAINTED.with_borrow(|seen| seen.iter().any(|id| id == "bevelNotched")), "the closed field paints its picture");

    PAINTED.with_borrow_mut(Vec::clear);
    h.get_by_role_and_label(Role::ComboBox, "Frame").click();
    h.run_steps(6);
    let announced: Vec<String> = h.query_all_by_role(Role::ListBoxOption).filter_map(|n| n.accesskit_node().label().map(|l| l.to_string())).collect();
    let mut painted = PAINTED.with_borrow(Clone::clone);
    painted.sort();
    painted.dedup();
    // The list scrolls, so only the rows in view are there. Each one has both its picture and its name.
    assert!(painted.len() >= 8, "pictures in the open list: {painted:?}");
    for id in &painted {
        assert!(announced.contains(&name_of(id)), "{id} has a picture but is not announced as {}: {announced:?}", name_of(id));
    }
    for name in &announced {
        assert!(painted.iter().any(|id| &name_of(id) == name), "{name} is listed without a picture: {painted:?}");
    }
}

#[test]
fn the_dialog_opens_at_angle_10_with_invert_off() {
    let (h, id) = open();
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    assert_eq!(fields.number("angle"), Some(10.0));
    assert!(matches!(fields.get("invert"), Some(FieldValue::Bool(false)) | None), "{:?}", fields.get("invert"));
    assert!(h.query_all_by_label("Angle").next().is_some(), "an Angle row");
    assert!(h.query_all_by_role(Role::CheckBox).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Invert"))), "an Invert checkbox");
    // What OK sends from the untouched dialog.
    let sent = super::super::command_params(PICTURE_FRAME, &fields);
    assert_eq!(sent["frame"], json!("bevelNotched"), "{sent}");
    assert_eq!(sent["angle"].as_f64(), Some(10.0), "{sent}");
    assert_eq!(sent["invert"], json!(false), "{sent}");
}

#[test]
fn editing_a_recorded_step_without_angle_opens_at_no_turn() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 72})).unwrap();
    let mut open_with = |recorded: serde_json::Value| {
        let id = crate::filter_dialog::open_smart_edit(&mut app, PICTURE_FRAME, recorded.as_object().unwrap(), serde_json::Value::Null).unwrap();
        app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().number("angle")
    };
    assert_eq!(open_with(json!({"frame": "stars"})), Some(0.0), "a step without angle turns nothing, so OK must not add a turn");
    assert_eq!(open_with(json!({"frame": "stars", "angle": 45})), Some(45.0));
}

#[test]
fn an_actions_step_without_angle_opens_at_no_turn() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 96, "height": 72})).unwrap();
    // A step with null parameters has none, and a step without Invert plays with it off, whatever an earlier dialog left.
    let cases = [
        (json!({"frame": "stars"}), 0.0, false),
        (json!({}), 0.0, false),
        (json!(null), 0.0, false),
        (json!({"frame": "stars", "angle": 45}), 45.0, false),
        (json!({"frame": "bevelNotched", "invert": true}), 0.0, true),
    ];
    for (recorded, want, invert) in cases {
        let id = crate::panels::actions::open_recorded_editor(&mut app, PICTURE_FRAME, &recorded).unwrap();
        let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
        assert_eq!(fields.number("angle"), Some(want), "{recorded}");
        let sent = super::super::command_params(PICTURE_FRAME, &fields);
        assert_eq!(sent["angle"].as_f64(), Some(want), "OK sends what the step had: {sent}");
        assert_eq!(sent["invert"], json!(invert), "{recorded}: {sent}");
    }
}
