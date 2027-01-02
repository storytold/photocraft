use photocraft_geom::Rect;
use serde_json::json;

fn smart_layer() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 32, 24), &[0.2, 0.3, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s
}

#[test]
fn blending_names_the_edited_filter_and_leaves_scripted_visibility_alone() {
    let mut s = smart_layer();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    s.execute("filter.other.offset", json!({"horizontal": 4, "undefinedAreas": "transparent"})).unwrap();
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();

    let command = "layer.smartFilter.blendingOptions";
    s.execute(command, json!({"index": 0, "opacity": 0.5})).unwrap();
    let state = s.active().unwrap();
    assert_eq!(state.history.undo_label(), Some("Edit Filter Blending Options( Gaussian Blur )"));
    let blur = &super::smart(&state.doc, state.active_layer.unwrap()).unwrap().smart_filters[0];
    assert!(!blur.visible);
    assert!((blur.opacity - 0.5).abs() < f32::EPSILON);

    // The dialog opts in through the same checked command as a script.
    s.execute(command, json!({"index": 0, "opacity": 0.5, "showFilter": true})).unwrap();
    let state = s.active().unwrap();
    assert!(super::smart(&state.doc, state.active_layer.unwrap()).unwrap().smart_filters[0].visible);

    // Without an index the command targets the top filter.
    s.execute(command, json!({"opacity": 0.75})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Edit Filter Blending Options( Offset )"));
    s.execute("filter.stylize.findEdges", json!({})).unwrap();
    s.execute(command, json!({"opacity": 0.25})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Smart Filter Blending Options"));
}

#[test]
fn blending_uses_the_filter_row_name_and_names_dialogs_without_a_menu_ellipsis() {
    for (command, params, expected) in [
        ("image.adjustments.vibrance", json!({"vibrance": 35}), "Edit Filter Blending Options( Color and vibrance )"),
        ("filter.blurGallery.pathBlur", json!({"paths": []}), "Edit Filter Blending Options( Blur Gallery )"),
        ("filter.render.clouds", json!({"seed": 5}), "Edit Filter Blending Options( Clouds )"),
        ("filter.render.differenceClouds", json!({"seed": 9}), "Edit Filter Blending Options( Difference Clouds )"),
    ] {
        let mut s = smart_layer();
        s.execute(command, params).unwrap();
        let state = s.active().unwrap();
        assert_eq!(super::smart(&state.doc, state.active_layer.unwrap()).unwrap().smart_filters[0].command, command);
        let before = state.history.past_len();
        s.execute("layer.smartFilter.blendingOptions", json!({"opacity": 0.5})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), before + 1, "{command}");
        assert_eq!(s.active().unwrap().history.undo_label(), Some(expected), "{command}");
        assert!(s.undo(), "{command}");
        assert_eq!(s.active().unwrap().history.redo_label(), Some(expected), "{command}");
    }
}

#[test]
fn plugin_blending_uses_the_layers_label_only_when_it_has_an_editor() {
    use photocraft_plugins::registry;

    // A no-op filter with either one editable control or no dialog. Unique ids and scoped
    // registry removal keep the fixture independent of other plug-in tests.
    struct Installed(&'static str);
    impl Drop for Installed {
        fn drop(&mut self) {
            registry::remove(self.0);
        }
    }
    for (id, controls, expected) in [
        (
            "test.blend-history.editable",
            r#"{"amount":{"type":"number","min":0,"max":1,"default":0.5}}"#,
            "Edit Filter Blending Options( Run Plug-in )",
        ),
        ("test.blend-history.immediate", "{}", "Smart Filter Blending Options"),
    ] {
        let manifest = format!(r#"{{"id":"{id}","name":"History Test Plug-in","version":"1","kind":"filter","params":{controls}}}"#);
        let escaped = manifest.replace('"', "\\\"");
        let manifest_len = manifest.len();
        let module = format!(
            r#"(module
  (memory (export "memory") 2)
  (global $next (mut i32) (i32.const 4096))
  (data (i32.const 16) "{escaped}")
  (func (export "pc_abi_version") (result i32) (i32.const 1))
  (func (export "pc_manifest") (result i64) (i64.or (i64.shl (i64.const {manifest_len}) (i64.const 32)) (i64.const 16)))
  (func (export "pc_alloc") (param $size i32) (result i32)
    (global.get $next)
    (global.set $next (i32.add (global.get $next) (local.get $size))))
  (func (export "pc_filter") (param i32 i32 i32 i32 i32 i32 i32 i32) (result i32) (i32.const 0)))"#
        );
        let _installed = Installed(id);
        registry::install_bytes(&wat::parse_str(module).unwrap()).unwrap();

        let mut s = smart_layer();
        s.execute("plugin.run", json!({"id": id})).unwrap();
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
        let before = s.active().unwrap().history.past_len();
        s.execute("layer.smartFilter.blendingOptions", json!({"opacity": 0.5, "showFilter": true})).unwrap();
        let state = s.active().unwrap();
        let filter = &super::smart(&state.doc, state.active_layer.unwrap()).unwrap().smart_filters[0];
        assert_eq!(filter.command, "plugin.run");
        assert!(filter.visible);
        assert_eq!(state.history.past_len(), before + 1);
        assert_eq!(state.history.undo_label(), Some(expected));
    }
}

#[test]
fn blending_a_hidden_missing_plugin_keeps_it_hidden() {
    use photocraft_color::BlendMode;
    use photocraft_doc::{LayerContent, SmartFilter};

    let id = "test.blend-history.unavailable";
    assert!(photocraft_plugins::registry::get(id).is_none());
    let mut s = smart_layer();
    s.edit("Keep missing plug-in", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.smart_filters.push(SmartFilter {
            command: "plugin.run".into(),
            params: json!({"id": id, "params": {}}),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: false,
        });
        Ok(())
    })
    .unwrap();

    let bounds = Rect::new(0, 0, 32, 24);
    let state = s.active().unwrap();
    let smart = super::smart(&state.doc, state.active_layer.unwrap()).unwrap();
    let pixels = smart.cache.as_ref().unwrap().read_region(bounds);
    let before = state.history.past_len();
    s.execute("layer.smartFilter.blendingOptions", json!({"index": 0, "blend": "multiply", "opacity": 0.5, "showFilter": true})).unwrap();
    let state = s.active().unwrap();
    let smart = super::smart(&state.doc, state.active_layer.unwrap()).unwrap();
    assert!(!smart.smart_filters[0].visible);
    assert_eq!(smart.smart_filters[0].blend, BlendMode::Multiply);
    assert_eq!(smart.smart_filters[0].opacity, 0.5);
    assert_eq!(smart.cache.as_ref().unwrap().read_region(bounds), pixels);
    assert_eq!(state.history.past_len(), before + 1);
    assert_eq!(state.history.undo_label(), Some("Smart Filter Blending Options"));
}
