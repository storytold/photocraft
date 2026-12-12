//! #18822: an adjustment layer with a mask greys Define Brush Preset (and the brush command it runs) and Define Pattern
//! while its mask is the target, as after #18232. Targeting its own adjustment icon (the composite, the document tab's
//! "RGB") makes them available, and they run; deleting the mask does too.

use super::*;

const COMMANDS: [&str; 3] = ["edit.defineBrushPreset", "brush.defineFromSelection", "edit.definePattern"];

/// A white 60 x 40 document with a black rectangle on a layer, under a new Invert adjustment layer with its mask.
fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "#ffffff"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Tip"})).unwrap();
    s.edit("BrushSrc", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(10, 10, 30, 25), &[0.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().mask.is_some());
    s
}

fn target(s: &mut Session, channel: Value) {
    s.execute("channel.target", json!({"channel": channel})).unwrap();
}

fn assert_refused(s: &Session, case: &str) {
    for command in COMMANDS {
        assert!(s.disabled_reason(command).is_some(), "{case}: {command} stays enabled");
    }
}

fn assert_enabled(s: &Session, case: &str) {
    for command in COMMANDS {
        assert_eq!(s.disabled_reason(command), None, "{case}: {command}");
    }
}

#[test]
fn the_mask_target_greys_them() {
    let mut s = document();
    assert_refused(&s, "the new adjustment layer's mask");
    target(&mut s, json!("composite"));
    target(&mut s, json!("mask"));
    assert_refused(&s, "the mask targeted again");
    for command in COMMANDS {
        assert!(s.execute(command, json!({"name": "Refused"})).is_err(), "{command} ran on the mask");
    }
}

#[test]
fn the_adjustment_icon_target_enables_and_runs_them() {
    let mut s = document();
    let patterns = s.patterns.items.len();
    let presets = s.tools.presets.len();
    target(&mut s, json!("composite"));
    assert_enabled(&s, "the adjustment icon");
    s.execute("edit.defineBrushPreset", json!({"name": "Preset"})).unwrap();
    s.execute("brush.defineFromSelection", json!({"name": "Tip"})).unwrap();
    s.execute("edit.definePattern", json!({"name": "Pattern"})).unwrap();
    assert_eq!(s.tools.presets.len(), presets + 2, "two brush presets defined");
    assert_eq!(s.patterns.items.len(), patterns + 1, "a pattern defined");
    // The icon target is the adjustment layer's own: the mask stays what painting edits.
    assert_eq!(s.active().unwrap().channel_view.target, photocraft_engine_core::channel_cmds::ChannelTarget::Composite);
}

#[test]
fn another_layer_or_a_mask_view_starts_on_the_mask() {
    // Another adjustment layer made after the icon was targeted starts on its own mask.
    let mut s = document();
    let first = s.active().unwrap().active_layer.unwrap();
    target(&mut s, json!("composite"));
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert_refused(&s, "a second adjustment layer");
    // Selecting the first one again targets its mask too, as clicking its row does.
    s.execute("layer.select", json!({"layer": first.0})).unwrap();
    assert_refused(&s, "the first adjustment layer selected again");

    // Showing the mask (Alt-click) keeps it the target, as before.
    let mut s = document();
    let layer = s.active().unwrap().active_layer.unwrap();
    target(&mut s, json!("composite"));
    s.execute("view.layerMask", json!({"layer": layer.0, "mode": "gray"})).unwrap();
    assert_refused(&s, "the mask shown");
}

#[test]
fn deleting_the_mask_still_enables_them() {
    let mut s = document();
    s.execute("layer.layerMask.delete", json!({})).unwrap();
    assert_enabled(&s, "no mask");
}
