use std::cell::RefCell;
use std::rc::Rc;

use super::super::{ControlRequest, Reply, handle};
use crate::{PhotocraftApp, Services};
use serde_json::{Value, json};

type Writes = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

/// An app whose write authority records what it is asked to write.
fn app_with_writes() -> (Box<PhotocraftApp>, Writes) {
    let writes: Writes = Rc::default();
    let recorded = writes.clone();
    let services = Services {
        automation_write: Some(Box::new(move |path, bytes| {
            recorded.borrow_mut().push((path.to_owned(), bytes.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    (PhotocraftApp::new(photocraft_engine::Session::new(), services), writes)
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, &ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

/// The decoded PNG as `(width, height, samples per pixel, bytes)`; it must be 8-bit.
fn decode(png_bytes: &[u8]) -> (u32, u32, usize, Vec<u8>) {
    use photocraft_codecs::{ChannelLayout, SampleType};
    let image = photocraft_codecs::decode(png_bytes).unwrap();
    assert_eq!(image.sample_type(), SampleType::U8);
    let samples = match image.layout() {
        ChannelLayout::Rgba => 4,
        ChannelLayout::Gray => 1,
        other => panic!("unexpected layout {other:?}"),
    };
    let (w, h) = image.dimensions();
    (w, h, samples, image.data().to_vec())
}

/// Two documents: index 0 is red and 40×30, index 1 is 20×20 and is the active one.
fn two_documents(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
}

#[test]
fn a_layer_of_another_document_is_read_without_switching_to_it() {
    let (mut app, writes) = app_with_writes();
    two_documents(&mut app);
    let active = app.session.active_index();
    let history = app.session.journal.len();
    let reply = call(&mut app, "doc.readLayer", json!({"index": 0, "x": 4, "y": 2, "width": 10, "height": 6, "path": "out/layer.png"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!((reply["result"]["width"].as_u64(), reply["result"]["height"].as_u64()), (Some(10), Some(6)));
    let writes = writes.borrow();
    assert_eq!(writes.len(), 1, "one file written");
    assert_eq!(writes[0].0, "out/layer.png");
    let (w, h, channels, bytes) = decode(&writes[0].1);
    assert_eq!((w, h, channels), (10, 6, 4));
    assert_eq!(&bytes[..4], &[255, 0, 0, 255], "document 0's red, not document 1's");
    assert_eq!(app.session.active_index(), active, "the active document did not change");
    assert_eq!(app.session.journal.len(), history, "a read records nothing in history");
}

#[test]
fn without_an_index_it_reads_the_active_document_whole() {
    let (mut app, writes) = app_with_writes();
    two_documents(&mut app);
    let reply = call(&mut app, "doc.readLayer", json!({"path": "whole.png"}));
    assert_eq!(reply["ok"], true, "{reply}");
    let (w, h, ..) = decode(&writes.borrow()[0].1);
    assert_eq!((w, h), (20, 20), "the active document's canvas");
}

#[test]
fn the_selection_reads_as_coverage_and_none_is_an_error() {
    let (mut app, writes) = app_with_writes();
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    let none = call(&mut app, "doc.readSelection", json!({"path": "mask.png"}));
    assert_eq!(none["ok"], false, "{none}");
    assert!(none["error"].as_str().unwrap().contains("no selection"), "{none}");
    assert!(writes.borrow().is_empty(), "a refused read writes nothing");
    app.run("select.rect", json!({"x": 5, "y": 4, "width": 10, "height": 6})).unwrap();
    let reply = call(&mut app, "doc.readSelection", json!({"path": "mask.png"}));
    assert_eq!(reply["ok"], true, "{reply}");
    let (w, h, channels, bytes) = decode(&writes.borrow()[0].1);
    assert_eq!((w, h, channels), (40, 30, 1));
    assert_eq!(bytes[(6 * w + 8) as usize], 255, "inside the selection");
    assert_eq!(bytes[0], 0, "outside it");
}

#[test]
fn bad_requests_are_refused_naming_the_problem_and_write_nothing() {
    let (mut app, writes) = app_with_writes();
    two_documents(&mut app);
    let mut error = |method: &str, params: Value| {
        let reply = call(&mut app, method, params);
        assert_eq!(reply["ok"], false, "{reply}");
        reply["error"].as_str().unwrap_or_default().to_owned()
    };
    assert!(error("doc.readLayer", json!({})).contains("missing `path`"));
    assert!(error("doc.readLayer", json!({"path": "a.png", "x": 1})).contains("needs all of x, y, width and height"));
    assert!(error("doc.readLayer", json!({"path": "a.png", "x": 1, "y": 1, "width": 0, "height": 4})).contains("non-empty rectangle"));
    assert!(error("doc.readLayer", json!({"path": "a.png", "bogus": 1})).contains("unknown field `bogus`"));
    assert!(error("doc.readSelection", json!({"path": "a.png", "layer": 3})).contains("unknown field `layer`"), "a selection has no layer");
    assert!(error("doc.readLayer", json!({"path": "a.png", "index": 9})).contains("no document at index 9"));
    assert!(error("doc.readLayer", json!({"path": "a.png", "layer": 9999})).to_lowercase().contains("layer"));
    assert!(writes.borrow().is_empty());
}

#[test]
fn without_write_authority_the_read_is_refused() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let reply = call(&mut app, "doc.readLayer", json!({"path": "a.png"}));
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(reply["error"].as_str().unwrap().contains("write authority is not configured"), "{reply}");
}
