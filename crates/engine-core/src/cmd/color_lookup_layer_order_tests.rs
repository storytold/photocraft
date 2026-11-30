//! #18364: a Color Lookup layer keeps the Data Order and Table Order its 3D `.cube` was read in, and an edit that
//! names only an order reads the kept file again in the new orders (the Properties panel's order radios).

use super::*;

/// `swap2.cube`: a 2³ table in the standard layout (red index fastest) whose output is (b, g, r).
fn swap2() -> String {
    let mut cube = String::from("LUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                cube.push_str(&format!("{b} {g} {r}\n"));
            }
        }
    }
    cube
}

/// The layer's table and the orders its kept file was read in.
fn held(s: &Session, layer: u64) -> (Vec<f32>, Option<(bool, bool)>) {
    match &s.active().unwrap().doc.layer(photocraft_doc::LayerId(layer)).unwrap().content {
        LayerContent::Adjustment(Adjustment::ColorLookup { lut, source, .. }) => {
            (lut.as_deref().cloned().unwrap_or_default(), source.as_ref().map(|s| (s.data_order_bgr, s.table_order_rgb)))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_order_alone_reads_the_kept_cube_again_and_is_remembered() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let layer = s.execute("layer.newAdjustmentLayer.colorLookup", json!({"data": swap2(), "fileName": "swap2.cube"})).unwrap()["layer"].as_u64().unwrap();
    let (as_written, orders) = held(&s, layer);
    assert_eq!(orders, Some((false, false)), "a new .cube is read in the default orders");
    let mut set = |p: Value| {
        let mut p = p;
        p["layer"] = json!(layer);
        s.execute("layer.setAdjustment", p).unwrap();
        held(&s, layer)
    };
    let (data_bgr, orders) = set(json!({"dataOrder": "bgr"}));
    assert_ne!(data_bgr, as_written, "Data Order BGR reads the lines the other way round");
    assert_eq!(orders, Some((true, false)));
    let (both, orders) = set(json!({"tableOrder": "rgb"}));
    assert_eq!(orders, Some((true, true)), "the order not given keeps the file's current one");
    assert_ne!(both, data_bgr);
    let (back, orders) = set(json!({"dataOrder": "rgb", "tableOrder": "bgr"}));
    assert_eq!((back, orders), (as_written, Some((false, false))), "the default orders give the file as written again");
}

#[test]
fn an_order_without_a_cube_changes_nothing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let layer = s.execute("layer.newAdjustmentLayer.colorLookup", json!({"lut": "warm"})).unwrap()["layer"].as_u64().unwrap();
    let before = held(&s, layer);
    s.execute("layer.setAdjustment", json!({"layer": layer, "dataOrder": "bgr", "tableOrder": "rgb"})).unwrap();
    assert_eq!(held(&s, layer), before, "a built-in look is no .cube file");
}
