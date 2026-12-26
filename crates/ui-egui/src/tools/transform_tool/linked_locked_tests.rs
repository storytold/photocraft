//! #28317: a layer linked to the Background, or to a position-locked layer, is refused with the "linked layers are
//! locked" alert instead of being transformed alone.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::menus::invoke;

const REFUSED: [(&str, &str); 4] = [
    ("edit.freeTransform", "Could not complete the Free Transform command because linked layers are locked."),
    ("edit.transform.scale", "Could not transform because linked layers are locked."),
    ("edit.transform.rotate180", "Could not rotate because linked layers are locked."),
    ("edit.transform.flipHorizontal", "Could not flip because linked layers are locked."),
];

struct Fixture {
    app: Box<PhotocraftApp>,
    ctx: egui::Context,
    /// The Background, A and B, bottom to top.
    layers: [LayerId; 3],
}

/// The Background and the pixel layers A and B; A is selected, and linked to `partner` (0 the Background, 2 B).
fn linked_to(partner: usize) -> Fixture {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    for (name, x) in [("A", 20), ("B", 150)] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": x, "y": 30, "width": 60, "height": 40})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    }
    let doc = &app.session.active().unwrap().doc;
    let layers = [doc.layers[0].id, doc.layers[1].id, doc.layers[2].id];
    app.run("layer.select", json!({"layer": layers[1].0})).unwrap();
    app.run("layer.select", json!({"layer": layers[partner].0, "mode": "add"})).unwrap();
    assert_eq!(app.run("layer.linkLayers", json!({})).unwrap()["linked"], true);
    app.run("layer.select", json!({"layer": layers[1].0})).unwrap();
    let ctx = app.ctx().clone();
    Fixture { app, ctx, layers }
}

fn alerts(app: &PhotocraftApp) -> Vec<String> {
    let open = app.framework.dialogs.open_dialogs().into_iter().filter(|d| d.key.as_deref() == Some("alert"));
    open.filter_map(|d| d.fields.as_ref()?.get("message").and_then(Value::as_str).map(str::to_string)).collect()
}

impl Fixture {
    fn run(&mut self, id: &str) -> Result<Value, String> {
        invoke(&mut self.app, &self.ctx, id, json!({}))
    }

    fn lock_position(&mut self, layer: usize) {
        self.app.run("layer.setProps", json!({"layer": self.layers[layer].0, "locks": {"position": true}})).unwrap();
    }

    /// `id` shows only the alert `message`, opens no box and leaves the document and History as they were.
    fn assert_refused(&mut self, id: &str, message: &str) {
        let st = self.app.session.active().unwrap();
        let (doc, steps) = (st.doc.clone(), st.history.past_len());
        assert_eq!(self.run(id), Err(message.to_string()), "{id}");
        assert_eq!(alerts(&self.app), [message], "{id}");
        assert!(self.app.ui.transform.is_none() && self.app.transform_preparing.is_none(), "{id}: no box opens");
        let st = self.app.session.active().unwrap();
        assert!(st.doc == doc && st.history.past_len() == steps, "{id}: nothing changed");
    }

    fn bounds(&self, layer: usize) -> photocraft_geom::Rect {
        self.app.session.active().unwrap().doc.layer(self.layers[layer]).unwrap().surface().unwrap().content_bounds()
    }
}

#[test]
fn a_layer_linked_to_the_background_is_refused() {
    for (id, message) in REFUSED {
        linked_to(0).assert_refused(id, message);
    }
    // A marquee doesn't lift it, for a box and for a turn.
    for (id, message) in [REFUSED[0], REFUSED[2]] {
        let mut f = linked_to(0);
        f.app.run("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 40})).unwrap();
        f.assert_refused(id, message);
    }
    // Selected pixels moved but not dropped yet keep floating.
    for (id, message) in [REFUSED[0], REFUSED[2]] {
        let mut f = linked_to(0);
        f.app.run("select.rect", json!({"x": 30, "y": 40, "width": 20, "height": 20})).unwrap();
        f.app.run("select.float", json!({"dx": 5})).unwrap();
        f.assert_refused(id, message);
        assert!(photocraft_engine::float_cmds::floating(f.app.session.active().unwrap()).is_some(), "{id}: still floating");
    }
    // Free Transform on a copy refuses before it makes the copy.
    linked_to(0).assert_refused("edit.freeTransformCopy", REFUSED[0].1);
}

#[test]
fn a_layer_linked_to_a_position_locked_layer_is_refused() {
    let mut f = linked_to(2);
    f.lock_position(2);
    f.assert_refused("edit.freeTransform", REFUSED[0].1);
}

#[test]
fn a_locked_selected_layer_keeps_its_own_text() {
    let own = "Could not complete the Free Transform command because the layer is locked.";
    for partner in [0, 2] {
        let mut f = linked_to(partner);
        f.lock_position(1);
        f.assert_refused("edit.freeTransform", own);
    }
    // Both the layer and the one linked to it.
    let mut f = linked_to(2);
    f.lock_position(1);
    f.lock_position(2);
    f.assert_refused("edit.freeTransform", own);
}

/// The refusals for a selected layer's own lock leave a floating selection floating as well.
#[test]
fn a_locked_selected_layer_keeps_selected_pixels_floating() {
    let transform = "Could not transform because the layer is locked.";
    let free_transform = "Could not complete the Free Transform command because the layer is locked.";
    let float = |f: &mut Fixture| {
        f.app.run("select.rect", json!({"x": 30, "y": 40, "width": 20, "height": 20})).unwrap();
        f.app.run("select.float", json!({"dx": 5})).unwrap();
    };
    // The Background selected too.
    for (id, message) in [("edit.freeTransform", free_transform), ("edit.transform.scale", transform), ("edit.transform.skew", transform)] {
        let mut f = linked_to(2);
        let (a, background) = (f.layers[1].0, f.layers[0].0);
        f.app.run("layer.select", json!({"layer": background})).unwrap();
        f.app.run("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
        float(&mut f);
        f.assert_refused(id, message);
        assert!(photocraft_engine::float_cmds::floating(f.app.session.active().unwrap()).is_some(), "{id}: still floating");
    }
}

#[test]
fn unlocked_linked_layers_still_transform_together() {
    for id in ["edit.freeTransform", "edit.transform.scale"] {
        let mut f = linked_to(2);
        f.run(id).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(f.app.ui.transform.as_ref().unwrap().layers, [f.layers[1].0, f.layers[2].0], "{id}: one box over both");
        assert!(alerts(&f.app).is_empty(), "{id}");
    }
}

/// The commands not measured with a link to the Background still work on the selected layer alone.
#[test]
fn the_other_commands_still_take_the_selected_layer_alone() {
    for id in ["edit.transform.rotate", "edit.transform.skew", "edit.transform.distort", "edit.transform.perspective", "edit.transform.warp"] {
        let mut f = linked_to(0);
        f.run(id).unwrap_or_else(|e| panic!("{id}: {e}"));
        let t = f.app.ui.transform.as_ref().unwrap_or_else(|| panic!("{id}: a box opens"));
        assert!(t.layer == f.layers[1].0 && t.layers.is_empty(), "{id}: over A alone");
    }
    for id in ["edit.transform.rotate90Cw", "edit.transform.rotate90Ccw", "edit.transform.flipVertical"] {
        let mut f = linked_to(0);
        let (background, steps) = (f.bounds(0), f.app.session.active().unwrap().history.past_len());
        f.run(id).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(f.bounds(0), background, "{id}: the Background stays");
        assert_eq!(f.app.session.active().unwrap().history.past_len(), steps + 1, "{id}: A turns");
    }
}

/// A caller that names the layer gets exactly that layer.
#[test]
fn a_named_layer_still_turns_alone() {
    for id in ["edit.transform.rotate180", "edit.transform.flipHorizontal"] {
        let mut f = linked_to(0);
        let (layer, steps) = (f.layers[1].0, f.app.session.active().unwrap().history.past_len());
        invoke(&mut f.app, &f.ctx, id, json!({"layer": layer})).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(f.app.session.active().unwrap().history.past_len(), steps + 1, "{id}");
    }
}

/// An unlinked mask that is targeted moves by itself, so the link of its layer doesn't matter.
#[test]
fn a_targeted_unlinked_mask_still_opens_its_box() {
    for (id, _) in &REFUSED[..2] {
        let mut f = linked_to(0);
        let layer = f.layers[1];
        f.app.run("layer.layerMask.revealAll", json!({})).unwrap();
        f.app.run("select.rect", json!({"x": 30, "y": 40, "width": 20, "height": 20})).unwrap();
        f.app.run("edit.fill", json!({"contents": "black", "target": "mask"})).unwrap();
        f.app.run("select.deselect", json!({})).unwrap();
        f.app
            .session
            .edit("unlink", |doc, _| {
                doc.layer_mut(layer).unwrap().mask.as_mut().unwrap().linked = false;
                Ok(())
            })
            .unwrap();
        f.app.run("channel.target", json!({"channel": "mask"})).unwrap();
        f.run(id).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(f.app.ui.transform.is_some() && alerts(&f.app).is_empty(), "{id}: the mask's own box opens");
    }
}

/// The conversion prompt of a video layer doesn't come before the refusal, which would change the layer.
#[test]
fn a_linked_video_layer_is_refused_without_the_conversion_prompt() {
    for (id, message) in &REFUSED[..2] {
        let mut f = linked_to(0);
        let layer = f.layers[1];
        f.app
            .session
            .edit("video", |doc, _| {
                let layer = doc.layer_mut(layer).unwrap();
                let frame = layer.surface().unwrap().clone();
                layer.video = Some(photocraft_doc::VideoData::new(vec![frame], 24.0));
                Ok(())
            })
            .unwrap();
        f.assert_refused(id, message);
    }
}
