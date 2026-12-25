//! #27810: the document tab marks an untagged RGB, CMYK or Gray document with "#" right after the depth ("RGB/8#") and
//! a tagged 32-bit RGB document with "*" ("RGB/32*"). A new document in its working space carries no mark at 8 and 16
//! bits; the modes and depths that were not measured keep the plain title.

use serde_json::{Value, json};

use super::tabs::tab_title_at;
use crate::PhotocraftApp;

fn app(params: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", params).unwrap();
    app
}

fn new(mode: &str, depth: u32) -> Box<PhotocraftApp> {
    app(json!({"width": 40, "height": 30, "mode": mode, "depth": depth}))
}

fn assign(app: &mut PhotocraftApp, profile: &str) {
    app.run("edit.assignProfile", json!({"profile": profile})).unwrap();
}

#[track_caller]
fn assert_title(app: &PhotocraftApp, end: &str) {
    let title = tab_title_at(app, 0, 100.0);
    assert!(title.ends_with(end), "{title} should end with {end}");
}

#[test]
fn a_document_without_a_profile_is_marked_and_a_new_one_is_not() {
    for (mode, name) in [("rgb", "RGB"), ("cmyk", "CMYK"), ("gray", "Gray")] {
        for depth in [8, 16] {
            let plain = format!("({name}/{depth})");
            let marked = format!("({name}/{depth}#)");
            assert_title(&app(json!({"width": 40, "height": 30, "mode": mode, "depth": depth, "profile": "working"})), &plain);
            assert_title(&app(json!({"width": 40, "height": 30, "mode": mode, "depth": depth, "profile": "none"})), &marked);
            let mut app = new(mode, depth);
            assert_title(&app, &plain);
            assign(&mut app, "none");
            assert_title(&app, &marked);
        }
    }
}

#[test]
fn assigning_the_working_space_removes_the_mark_and_undo_brings_it_back() {
    let mut app = app(json!({"width": 40, "height": 30, "profile": "none"}));
    assign(&mut app, "working");
    assert_title(&app, "(RGB/8)");
    app.run("history.undo", json!({})).unwrap();
    assert_title(&app, "(RGB/8#)");
}

#[test]
fn a_file_without_an_embedded_profile_is_marked() {
    use photocraft_engine::color_cmds::ColorExt;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let size = photocraft_doc::Size::new(4, 4);
    let white = photocraft_color::Color::WHITE;
    let doc = photocraft_doc::Document::with_background("file", size, photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8, white);
    app.session.open_document(doc, None);
    assert_title(&app, "(RGB/8#)");
}

#[test]
fn a_tagged_32_bit_rgb_document_is_marked() {
    let mut app = new("rgb", 32);
    assert_title(&app, "(RGB/32*)");
    assign(&mut app, "working");
    assert_title(&app, "(RGB/32*)");
}

#[test]
fn documents_that_were_not_measured_keep_the_plain_title() {
    assert_title(&app(json!({"width": 40, "height": 30, "depth": 32, "profile": "none"})), "(RGB/32)");
    assert_title(&new("gray", 32), "(Gray/32)");
    assert_title(&new("lab", 8), "(Lab/8)");
    assert_title(&app(json!({"width": 40, "height": 30, "mode": "bitmap"})), "(Bitmap)");
}
