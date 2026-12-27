//! #30059: the order of the Texture, Light and Pattern Type entries of the Filter Gallery, with the defaults they had.

use serde_json::json;

use super::*;

const TEXTURES: &str = "brick|burlap|canvas|sandstone";
const GLASS: &str = "blocks|canvas|frosted|tinyLens";
const LIGHTS: &str = "bottom|bottomLeft|left|topLeft|top|topRight|right|bottomRight";
const PATTERNS: &str = "circle|dot|line";

/// Filter, setting, entries in order, default.
const LISTS: [(&str, &str, &str, &str); 12] = [
    ("conteCrayon", "texture", TEXTURES, "canvas"),
    ("roughPastels", "texture", TEXTURES, "canvas"),
    ("texturizer", "texture", TEXTURES, "canvas"),
    ("underpainting", "texture", TEXTURES, "canvas"),
    ("glass", "texture", GLASS, "frosted"),
    ("conteCrayon", "light", LIGHTS, "top"),
    ("plaster", "light", LIGHTS, "top"),
    ("texturizer", "light", LIGHTS, "top"),
    ("underpainting", "light", LIGHTS, "top"),
    ("basRelief", "light", LIGHTS, "bottom"),
    ("roughPastels", "light", LIGHTS, "bottom"),
    ("halftonePattern", "patternType", PATTERNS, "dot"),
];

#[test]
fn the_window_lists_the_entries_in_order_and_opens_with_the_default() {
    for (filter, key, order, default) in LISTS {
        let param = PcCatalog.filter(filter).unwrap().params.into_iter().find(|p| p.key == key).unwrap();
        let ParamKind::Choice { options, default: opens_with, .. } = param.kind else { panic!("{filter} {key} is a list") };
        let ids: Vec<&str> = options.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids.join("|"), order, "{filter} {key}");
        // A list that declares none opens with its first entry.
        assert_eq!(opens_with.as_deref().unwrap_or(ids[0]), default, "{filter} {key}");
    }
}

/// The active layer after the filter's own command ran with `params` on a gradient.
fn rendered(filter: &str, params: Value) -> Vec<f32> {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 48, "height": 48, "background": "white"})).unwrap();
    app.session
        .edit("gradient", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for (x, y) in (0..48).flat_map(|y| (0..48).map(move |x| (x, y))) {
                let mut pixel = vec![(x + y) as f32 / 96.0; surface.channels()];
                *pixel.last_mut().unwrap() = 1.0;
                surface.write_pixel(x, y, &pixel);
            }
            Ok(())
        })
        .unwrap();
    app.run(&format!("filter.gallery.{filter}"), params).unwrap();
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

#[test]
fn a_command_without_the_setting_runs_with_the_default() {
    for (filter, key, order, default) in LISTS {
        let without = rendered(filter, json!({}));
        assert!(without == rendered(filter, json!({key: default})), "{filter} {key}: {default}");
        let other = order.split('|').find(|name| *name != default).unwrap();
        assert!(without != rendered(filter, json!({key: other})), "{filter} {key}: {other} looks different");
    }
}
