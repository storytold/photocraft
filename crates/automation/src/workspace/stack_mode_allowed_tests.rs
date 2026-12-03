//! Stack Mode commands are in-memory on an embedded smart object (#18298).

use super::authorize_engine_command;

const STACK_MODES: &[&str] = &[
    "layer.smartObjects.stackMode.none",
    "layer.smartObjects.stackMode.entropy",
    "layer.smartObjects.stackMode.kurtosis",
    "layer.smartObjects.stackMode.maximum",
    "layer.smartObjects.stackMode.mean",
    "layer.smartObjects.stackMode.median",
    "layer.smartObjects.stackMode.minimum",
    "layer.smartObjects.stackMode.range",
    "layer.smartObjects.stackMode.skewness",
    "layer.smartObjects.stackMode.standardDeviation",
    "layer.smartObjects.stackMode.summation",
    "layer.smartObjects.stackMode.variance",
];

#[test]
fn stack_mode_commands_are_allowed_without_a_path() {
    for id in STACK_MODES {
        assert!(authorize_engine_command(id, &serde_json::json!({})).is_ok(), "{id} should run over automation");
    }
}

#[test]
fn path_taking_smart_object_commands_stay_refused() {
    for id in
        ["layer.smartObjects.exportContents", "layer.smartObjects.replaceContents", "layer.smartObjects.relinkToFile", "layer.smartObjects.convertToLinked"]
    {
        assert!(authorize_engine_command(id, &serde_json::json!({})).is_err(), "{id} still needs a scoped path");
    }
}

/// A linked smart object's file outside the roots is never read: Stack Mode is refused and the
/// document keeps its mode, pixels and history (#18298).
#[test]
fn stack_mode_on_a_linked_file_outside_the_roots_is_refused() {
    use photocraft_engine::doc::{LayerContent, SmartSource};

    let base = std::env::temp_dir().join(format!("pc-stack-mode-linked-{}", std::process::id()));
    let root = base.join("workspace");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&root).unwrap();
    let red = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, [255, 0, 0].repeat(64)).unwrap();
    let outside = base.join("red.png");
    std::fs::write(&outside, photocraft_codecs::encode(&red, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();

    let mut h = crate::Headless::with_workspace(crate::AuthorizedWorkspace::new(Some(&root), Some(&root)).unwrap());
    h.handle("engine.execute", serde_json::json!({"command": "file.new", "params": {"width": 8, "height": 8, "background": "white"}})).unwrap();
    h.handle("engine.execute", serde_json::json!({"command": "layer.smartObjects.convertToSmartObject", "params": {}})).unwrap();
    let state = h.session.active_mut().unwrap();
    let LayerContent::Smart(smart) = &mut std::sync::Arc::make_mut(state.doc_mut()).layers[0].content else { panic!("smart object") };
    smart.source = SmartSource::Linked { path: outside.to_string_lossy().into_owned() };
    let before = h.session.active().unwrap().doc.clone();
    let entries = h.session.active().unwrap().history.entries();

    for id in STACK_MODES {
        let refused = h.handle("engine.execute", serde_json::json!({"command": id, "params": {}}));
        assert!(refused.is_err(), "{id} must not read a linked file outside the roots");
    }
    let state = h.session.active().unwrap();
    assert_eq!(state.doc, before, "the mode and the rendering are unchanged");
    assert_eq!(state.history.entries(), entries, "a refused command adds no history step");
    // Release directory capabilities before cleanup on Windows.
    drop(h);
    std::fs::remove_dir_all(base).unwrap();
}
