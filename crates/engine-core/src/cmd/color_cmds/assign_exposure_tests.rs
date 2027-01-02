use photocraft_doc::{LayerContent, SmartObject, SmartSource};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const RAMP: Rect = Rect::new(0, 0, 3, 1);

fn exposed(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 3, "height": 1, "mode": "gray", "depth": depth})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "dot-gain-20-compat"})).unwrap();
    s.edit("Gray ramp", |doc, id| {
        doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap().write_region(RAMP, &[0.2, 1.0, 0.5, 1.0, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("image.adjustments.exposure", json!({"exposure": 1.0})).unwrap();
    s
}

fn smart(s: &Session) -> &SmartObject {
    let st = s.active().unwrap();
    let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("expected a smart object") };
    sm
}

#[test]
fn assigning_a_new_gray_curve_redraws_exposure_and_undo_restores_both() {
    for depth in [8, 16] {
        let mut s = exposed(depth);
        let cached = |s: &Session| smart(s).cache.as_ref().unwrap().read_region(RAMP);
        let before = cached(&s);
        let old_profile = s.active().unwrap().doc.icc_profile.clone();
        let steps = s.active().unwrap().history.past_len();

        s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).unwrap();
        let st = s.active().unwrap();
        let fresh = crate::smart_cmds::render(&st.doc, smart(&s)).unwrap().unwrap().read_region(RAMP);
        assert_ne!(before, fresh);
        assert_eq!(cached(&s), fresh, "{depth}-bit");
        assert_eq!(st.history.past_len(), steps + 1);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.icc_profile, old_profile);
        assert_eq!(cached(&s), before);

        s.execute("edit.redo", json!({})).unwrap();
        s.execute("color.profileMismatch", json!({"action": "discard"})).unwrap();
        let untagged = crate::smart_cmds::render(&s.active().unwrap().doc, smart(&s)).unwrap().unwrap().read_region(RAMP);
        assert_ne!(untagged, fresh);
        assert_eq!(cached(&s), untagged);
    }
}

#[test]
fn an_unavailable_source_blocks_only_a_needed_exposure_redraw() {
    let mut s = exposed(8);
    s.edit("Missing link", |doc, id| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id.unwrap()).unwrap().content else { panic!("expected a smart object") };
        let missing = std::env::temp_dir().join(format!("photocraft-missing-exposure-{}.pcraft", std::process::id()));
        assert!(!missing.exists());
        sm.source = SmartSource::Linked { path: missing.to_string_lossy().into_owned() };
        Ok(())
    })
    .unwrap();
    s.execute("edit.assignProfile", json!({"profile": "sgray"})).unwrap();
    let old_profile = s.active().unwrap().doc.icc_profile.clone();
    let before = smart(&s).cache.as_ref().unwrap().read_region(RAMP);
    let steps = s.active().unwrap().history.past_len();
    let gamma = json!({"profile": "gray-gamma-2.2"});
    let err = s.execute("edit.assignProfile", gamma.clone()).unwrap_err();
    assert!(err.to_string().contains("unavailable"), "{err}");
    assert_eq!(s.active().unwrap().doc.icc_profile, old_profile);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert_eq!(smart(&s).cache.as_ref().unwrap().read_region(RAMP), before);
    s.edit("Hide Exposure", |doc, id| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id.unwrap()).unwrap().content else { panic!("expected a smart object") };
        sm.smart_filters[0].visible = false;
        Ok(())
    })
    .unwrap();
    s.execute("edit.assignProfile", gamma).unwrap();
}

#[test]
fn a_visible_plugin_filter_that_is_not_installed_blocks_the_redraw() {
    let mut s = exposed(8);
    s.edit("Add plug-in filter", |doc, id| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id.unwrap()).unwrap().content else { panic!("expected a smart object") };
        let filter = photocraft_doc::SmartFilter {
            command: "plugin.run".into(),
            params: json!({"id": "test.assign-exposure.not-installed", "params": {}}),
            blend: photocraft_color::BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        };
        sm.smart_filters.push(filter);
        Ok(())
    })
    .unwrap();
    s.execute("edit.assignProfile", json!({"profile": "sgray"})).unwrap();
    let old_profile = s.active().unwrap().doc.icc_profile.clone();
    let before = smart(&s).cache.as_ref().unwrap().read_region(RAMP);
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).is_err());
    assert_eq!(s.active().unwrap().doc.icc_profile, old_profile);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert_eq!(smart(&s).cache.as_ref().unwrap().read_region(RAMP), before);
}
