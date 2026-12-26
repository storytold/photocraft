use super::*;

fn stack(background: Option<bool>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.edit("stack", |doc, active| {
        let raster = |name| Layer::raster(name, PixelFormat::RGBA8);
        let mut bottom = doc.layers[0].clone();
        if let Some(visible) = background {
            bottom.visible = visible;
        } else {
            bottom.name = "Layer 0".into();
            bottom.locks = Default::default();
            bottom.locks.position = true;
        }
        let mut hidden = raster("Hid");
        hidden.visible = false;
        let mut group = Layer::group("Grp", vec![raster("Kid1"), raster("Kid2")]);
        group.locks.pixels = true;
        let top = raster("Top");
        *active = Some(top.id);
        doc.layers = vec![bottom, raster("Base"), raster("Clip"), hidden, raster("Txt"), group, top].into();
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn merge_uses_the_target_name_and_position_and_keeps_hidden_layers() {
    for (background, target, multiple, expected, roots) in [
        (None, Some("Clip"), false, "Clip", &["Clip", "Hid"][..]),
        (None, Some("Kid1"), false, "Kid1", &["Hid", "Kid1"]),
        (None, None, false, "Top", &["Hid", "Top"]),
        (None, Some("Clip"), true, "Top", &["Hid", "Top"]),
        (None, Some("Hid"), true, "Layer 0", &["Layer 0", "Hid"]),
        (Some(false), Some("Top"), false, "Top", &["Background", "Hid", "Top"]),
        (Some(true), Some("Top"), false, "Background", &["Background", "Hid"]),
    ] {
        let mut s = stack(background);
        let d = s.active().unwrap();
        let hidden = d.doc.layers[3].clone();
        let id = target.map(|name| d.doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id);
        let mut ids = id.into_iter().collect::<Vec<_>>();
        if multiple {
            ids.push(d.doc.layers.last().unwrap().id);
        }
        crate::layer_multi_cmds::reselect(&mut s, ids, id);
        if id.is_none() {
            s.execute("select.deselectLayers", json!({})).unwrap();
        }
        let doc = &s.active().unwrap().doc;
        let locks = doc.effective_locks(doc.walk().into_iter().find(|(_, _, l)| l.name == expected).unwrap().2.id);
        let steps = s.active().unwrap().history.past_len();
        s.execute("layer.mergeVisible", json!({})).unwrap();
        let d = s.active().unwrap();
        let merged = d.doc.layer(d.active_layer.unwrap()).unwrap();
        assert_eq!(merged.name, expected);
        assert_eq!(merged.locks, locks, "{expected}");
        assert!(d.doc.layers.iter().map(|l| l.name.as_str()).eq(roots.iter().copied()));
        assert_eq!(d.doc.layer(hidden.id), Some(&hidden));
        assert_eq!(d.doc.is_background(merged.id), background == Some(true));
        assert_eq!(d.history.past_len(), steps + 1);
    }
}
