//! #30902: the prompt for a file without a profile starts on the choice confirmed last for its color mode.

use super::*;
use crate::Services;
use photocraft_doc::{Color, Document, SampleType, Size};
use photocraft_engine::Session;

const LEAVE: &str = "leaveAsIs";
const ASSIGN: &str = "assignWorking";

/// An app that asks about files without a profile. A file's name says its color mode.
fn app() -> Box<PhotocraftApp> {
    let import = |name: &str, _: &[u8], _: &photocraft_io::ImportOptions| {
        let mode = match name {
            n if n.contains("cmyk") => ColorMode::Cmyk,
            n if n.contains("gray") => ColorMode::Grayscale,
            n if n.contains("duotone") => ColorMode::Duotone,
            _ => ColorMode::Rgb,
        };
        Ok((Document::with_background(name, Size::new(8, 8), mode, SampleType::U8, Color::WHITE), Vec::new()))
    };
    let mut app = PhotocraftApp::new(Session::new(), Services { import: Some(Box::new(import)), ..Default::default() });
    app.run("edit.colorSettings", json!({"askOnMissing": true})).unwrap();
    app
}

fn open_file(app: &mut PhotocraftApp, name: &str) {
    app.open_file(&format!("/pics/{name}"), b"x").unwrap();
}

/// The choice the prompt on screen stands on.
fn choice(app: &PhotocraftApp) -> String {
    assert!(app.framework.dialogs.is_open::<ProfileMismatchDialog>(), "the prompt is up");
    app.framework.dialogs.open_dialogs()[0].fields.as_ref().unwrap()["action"].as_str().unwrap().to_owned()
}

fn pick(app: &mut PhotocraftApp, action: &str) {
    let (ctx, id) = (app.ctx().clone(), app.framework.dialogs.open_dialogs()[0].id);
    app.framework.dialogs.set_json_field(&ctx, id, "action", json!(action)).unwrap();
}

/// OK, or Cancel, on the prompt.
fn close(app: &mut PhotocraftApp, ok: bool) {
    let (ctx, id) = (app.ctx().clone(), app.framework.dialogs.open_dialogs()[0].id);
    if ok { crate::dialogs::confirm(app, &ctx, id) } else { crate::dialogs::cancel(app, &ctx, id) }.unwrap();
    take(app, &ctx);
}

/// Opens `name`, answers its prompt with `action` and returns the choice the prompt started on.
fn answer_file(app: &mut PhotocraftApp, name: &str, action: &str) -> String {
    open_file(app, name);
    let started = choice(app);
    pick(app, action);
    close(app, true);
    started
}

#[test]
fn the_next_file_of_the_mode_starts_on_the_last_choice() {
    let mut app = app();
    let started = [ASSIGN, ASSIGN, LEAVE, LEAVE].map(|action| answer_file(&mut app, "a.png", action));
    assert_eq!(started, [LEAVE, ASSIGN, ASSIGN, LEAVE]);
}

#[test]
fn files_of_one_open_start_on_the_choice_for_the_file_before() {
    let mut app = app();
    open_file(&mut app, "a.png");
    open_file(&mut app, "b.png");
    pick(&mut app, ASSIGN);
    close(&mut app, true);
    assert_eq!((app.session.documents().len(), choice(&app).as_str()), (1, ASSIGN), "the second file asks");
}

#[test]
fn each_color_mode_remembers_its_own_choice() {
    // The prompt words a Duotone file as RGB, but its choice is not an RGB file's.
    let files = ["a.png", "cmyk.tif", "gray.tif", "duotone.tif"];
    // One mode at a time picks Assign, so a choice that also lands in another mode's memory shows.
    for assigned in files {
        let mut app = app();
        answer_file(&mut app, assigned, ASSIGN);
        for name in files.into_iter().filter(|&name| name != assigned) {
            assert_eq!(answer_file(&mut app, name, LEAVE), LEAVE, "{name} after Assign for {assigned}");
        }
        // Asked last, so a Leave from another mode that also lands in this one's memory shows.
        assert_eq!(answer_file(&mut app, assigned, LEAVE), ASSIGN, "{assigned} after Leave for the other modes");
    }
}

#[test]
fn cancel_changes_nothing() {
    let mut app = app();
    answer_file(&mut app, "a.png", ASSIGN);
    open_file(&mut app, "b.png");
    pick(&mut app, LEAVE);
    close(&mut app, false);
    open_file(&mut app, "c.png");
    assert_eq!(choice(&app), ASSIGN);
}
