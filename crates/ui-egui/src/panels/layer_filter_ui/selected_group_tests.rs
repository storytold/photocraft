//! #27796: the Layers panel filter's Selected type (Select › Isolate Layers) lists a selected group with everything
//! inside it, and a layer selected inside a group still without that group.

use egui::Modifiers;
use photocraft_doc::{Layer, LayerContent, LayerId, PixelFormat};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness, layer_id, name_point, row_drawn};

/// Bottom to top: Background, "Outer" (a group holding "Inside" and the group "Nested", which holds "Deep") and "Loose".
fn fixture() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.edit("nest", |doc, _| {
        let nested = Layer::group("Nested", vec![Layer::raster("Deep", PixelFormat::RGBA8)]);
        doc.layers.push(Layer::group("Outer", vec![Layer::raster("Inside", PixelFormat::RGBA8), nested]));
        doc.layers.push(Layer::raster("Loose", PixelFormat::RGBA8));
        Ok(())
    })
    .unwrap();
    harness(s)
}

/// Select `name` alone and filter by Selected, as a script does.
fn isolate(h: &mut H, name: &str) {
    let layer = layer_id(h.state(), name).0;
    h.state_mut().run("layer.select", json!({"layer": layer})).unwrap();
    h.state_mut().run("select.isolateLayers", json!({"on": true})).unwrap();
    h.run_steps(4);
}

/// The layers the panel draws a row for, top to bottom.
fn rows(h: &H) -> Vec<&'static str> {
    ["Loose", "Outer", "Nested", "Deep", "Inside", "Background"].into_iter().filter(|name| row_drawn(h, name)).collect()
}

fn selected(h: &H) -> Vec<LayerId> {
    h.state().session.active().unwrap().selected_layers().to_vec()
}

#[test]
fn a_selected_group_is_listed_with_everything_inside_it() {
    let mut h = fixture();
    isolate(&mut h, "Outer");
    assert_eq!(rows(&h), ["Outer", "Nested", "Deep", "Inside"]);
    assert_eq!(selected(&h), [layer_id(h.state(), "Outer")], "listing the contents selects none of them");

    // The contents are reachable: a click selects one, and the list stays.
    let at = name_point(&h, "Deep");
    click(&mut h, at, Modifiers::NONE);
    assert_eq!(selected(&h), [layer_id(h.state(), "Deep")]);
    assert_eq!(rows(&h), ["Outer", "Nested", "Deep", "Inside"]);
}

#[test]
fn a_layer_selected_inside_a_group_is_listed_alone() {
    let mut h = fixture();
    isolate(&mut h, "Nested");
    assert_eq!(rows(&h), ["Nested", "Deep"], "neither the group that holds it nor its sibling");
    isolate(&mut h, "Inside");
    assert_eq!(rows(&h), ["Inside"]);
}

/// The type lists what closed groups hold, as it does for a layer selected inside one.
#[test]
fn a_closed_group_is_listed_with_its_contents() {
    let mut h = fixture();
    let outer = layer_id(h.state(), "Outer");
    h.state_mut()
        .session
        .edit("close", |doc, _| {
            if let Some(LayerContent::Group(group)) = doc.layer_mut(outer).map(|l| &mut l.content) {
                group.expanded = false;
            }
            Ok(())
        })
        .unwrap();
    h.run_steps(4);
    assert_eq!(rows(&h), ["Loose", "Outer", "Background"], "closed, unfiltered");
    isolate(&mut h, "Outer");
    assert_eq!(rows(&h), ["Outer", "Nested", "Deep", "Inside"]);
}
