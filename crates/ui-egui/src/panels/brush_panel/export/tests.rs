use super::*;
use crate::app::framework::BuildApp as _;
use craft::host::{Picked, ScriptedFiles};
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable as _},
};
use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

type Written = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

fn app() -> (Box<PhotocraftApp>, Arc<ScriptedFiles>, Written) {
    let files = Arc::new(ScriptedFiles::held());
    let written = Written::default();
    let log = written.clone();
    let services = crate::Services {
        files: Some(files.clone()),
        write: Some(Box::new(move |path, bytes| {
            log.borrow_mut().push((path.to_owned(), bytes.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    (PhotocraftApp::new(photocraft_engine::Session::new(), services), files, written)
}

/// Opens the canvas Brush Preset picker's gear menu and clicks Export Selected Brushes…; whether the
/// row was enabled.
fn click_row(app: Box<PhotocraftApp>) -> (Harness<'static, Box<PhotocraftApp>>, bool) {
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let r = h.state().last_canvas_rect;
    crate::brush_picker::open(h.state_mut(), [r.left() + 20.0, r.top() + 10.0]);
    h.run_steps(3);
    h.get_by_label("Brush Preset Options").click();
    h.run_steps(2);
    let row = h.get_by_label("Export Selected Brushes…");
    let enabled = !row.accesskit_node().is_disabled();
    row.click();
    h.run_steps(3);
    (h, enabled)
}

fn painting(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = crate::state::Tool::Brush;
    app.sync_views();
}

/// The gear menu's row writes the selected preset alone to the file picked.
#[test]
fn the_gear_row_saves_the_selected_brush() {
    let (mut app, files, written) = app();
    painting(&mut app);
    app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    let (mut h, enabled) = click_row(app);
    assert!(enabled);
    assert_eq!(files.requests().last(), Some(&save_request()));
    files.answer(Picked::Paths(vec![PathBuf::from("chalk.abr")])).unwrap();
    h.state_mut().poll_file_dialog();

    let written = written.borrow();
    let [(path, bytes)] = written.as_slice() else { panic!("{} files", written.len()) };
    assert_eq!(path, "chalk.abr");
    let names: Vec<_> = photocraft_io::abr_map::read_abr(bytes, "g").unwrap().presets.into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["Chalk"]);
    let ui = &h.state().ui;
    assert!(!ui.status_error && ui.status.contains("chalk.abr"), "{}", ui.status);
}

#[test]
fn the_gear_row_is_greyed_without_a_selected_brush() {
    let (mut app, files, _) = app();
    painting(&mut app);
    app.session.tools.current_preset = None;
    let (_h, enabled) = click_row(app);
    assert!(!enabled && files.requests().is_empty());
}

/// A control client can't reach the person's save dialog or its writer through the row.
#[test]
fn automation_cannot_open_the_save_dialog() {
    let (mut app, files, written) = app();
    app.automation_input = true;
    assert!(save(&mut app, json!({"presets": ["Chalk"]})).is_err());
    assert!(files.requests().is_empty() && written.borrow().is_empty());
}

/// What the file can't hold is in the status line, not dropped in silence.
#[test]
fn the_status_names_what_was_lost() {
    let line = status(1, "a.abr", &[json!("The blend mode can't be saved in an .abr file: \"X\"")]);
    assert!(line.contains("a.abr") && line.contains("blend mode"), "{line}");
}
