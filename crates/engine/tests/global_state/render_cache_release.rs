//! Closing the last document releases what rendering documents left in the shared caches: effect
//! maps, combined masks, smart filter stages and shape strokes. The caches are per process, so
//! these tests take turns with the others here.
use photocraft_engine::{Session, smart_cmds};
use serde_json::json;

fn held() -> [usize; 4] {
    [photocraft_compose::effect_cache_bytes(), photocraft_compose::masks::cache_bytes(), smart_cmds::stack_cache_bytes(), smart_cmds::source_cache_bytes()]
}

/// A document whose render fills the caches: an effect, a feathered mask and a filtered smart object.
fn document(s: &mut Session) {
    s.execute("file.new", json!({"width": 256, "height": 256, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 40, "y": 40, "width": 120, "height": 120})).unwrap();
    s.execute("edit.fill", json!({"color": "#cc4422"})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s.execute("layer.layerMask.edit", json!({"feather": 4})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"size": 10})).unwrap();
    draw(s);
    let background = s.active().unwrap().doc.layers[0].id.0;
    s.execute("layer.select", json!({"layer": background})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    draw(s);
}

fn draw(s: &Session) {
    photocraft_compose::flatten_to_surface(&s.active().unwrap().doc, photocraft_color::PixelFormat::RGBA8, None);
}

fn released() {
    while photocraft_engine_core::Session::documents_being_released() > 0 {
        std::thread::yield_now();
    }
}

#[test]
fn closing_the_last_document_empties_the_render_caches() {
    let _turn = crate::lock(&crate::PROCESS);
    for (close, params) in [("file.close", json!({"save": "discard"})), ("file.closeAll", json!({}))] {
        let mut s = Session::new();
        s.execute("edit.purge.all", json!({})).ok();
        document(&mut s);
        document(&mut s);
        let [effects, masks, stages, _] = held();
        assert!(effects > 0 && masks > 0 && stages > 0, "{:?}", held());
        s.execute("file.close", json!({"save": "discard"})).unwrap();
        released();
        let [effects, masks, stages, _] = held();
        assert!(effects > 0 && masks > 0 && stages > 0, "{close}: the open document keeps them: {:?}", held());
        s.execute(close, params).unwrap();
        released();
        assert_eq!(held(), [0; 4], "{close}: nothing is open");
    }
}

/// A batch closes its files in a session of its own while the user's documents stay open.
#[test]
fn a_batch_closing_its_file_keeps_the_render_caches() {
    let _turn = crate::lock(&crate::PROCESS);
    let mut user = Session::new();
    document(&mut user);
    let before = held();
    let mut batch = Session::new();
    batch.recording.batch_depth = 1;
    batch.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    batch.execute("file.close", json!({"save": "discard"})).unwrap();
    released();
    assert_eq!(held()[..3], before[..3]);
}
