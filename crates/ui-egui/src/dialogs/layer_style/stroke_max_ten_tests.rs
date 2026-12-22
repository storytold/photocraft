//! #15004: the Layer Style dialog adds no eleventh Stroke, while a file with more than ten strokes
//! keeps them all when it opens and when the dialog's OK applies the style.

use super::tests::{app_with_layer, draft, edit, ok};
use super::*;

/// The sizes of the active layer's strokes, in order.
fn stroke_sizes(app: &PhotocraftApp) -> Vec<f32> {
    let state = app.session.active().expect("a document is open");
    let layer = state.doc.layer(state.active_layer.expect("a layer is active")).expect("the active layer exists");
    layer
        .effects
        .items
        .iter()
        .filter_map(|e| match e {
            Effect::Stroke(stroke) => Some(stroke.size),
            _ => None,
        })
        .collect()
}

/// The Stroke page as the app's dialog opens with it.
fn stroke_spec() -> EffectSpec {
    let spec = specs(&blend_keys(), &Map::new(), 120.0).into_iter().find(|spec| spec.kind == EffectKind::Stroke);
    spec.expect("the dialog has a Stroke page")
}

/// An app with a layer holding `n` strokes of sizes 1..=n, added as the command does.
fn app_with_strokes(n: usize) -> Box<PhotocraftApp> {
    let mut app = app_with_layer(32);
    for size in 1..=n {
        app.run("layer.layerStyle.stroke", json!({"size": size, "add": true})).unwrap();
    }
    app
}

/// PSD bytes of a document whose one layer holds twelve strokes of distinct sizes, more than the
/// dialog adds: a file from another application or a script.
fn psd_with_twelve_strokes() -> Vec<u8> {
    let app = app_with_strokes(1);
    let state = app.session.active().unwrap();
    let mut doc = (*state.doc).clone();
    let layer = doc.layer_mut(state.active_layer.unwrap()).unwrap();
    let one = layer.effects.items[0].clone();
    layer.effects.items = (1..=12)
        .map(|size| {
            let mut effect = one.clone();
            if let Effect::Stroke(stroke) = &mut effect {
                stroke.size = size as f32;
            }
            effect
        })
        .collect();
    photocraft_io::document_to_psd(&doc).unwrap().to_bytes().unwrap()
}

#[test]
fn a_psd_with_more_than_ten_strokes_keeps_them_all_on_load_and_on_ok() {
    let services = crate::Services {
        import: Some(Box::new(|name, bytes, opts| {
            photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    app.open_bytes("twelve-strokes.psd", &psd_with_twelve_strokes()).unwrap();
    let walk = app.session.active().unwrap().doc.walk();
    let layer = walk.iter().find(|(_, _, l)| l.effects.items.iter().any(|e| matches!(e, Effect::Stroke(_)))).map(|(_, _, l)| l.id);
    app.run("layer.select", json!({"layer": layer.expect("the file's layer has its strokes").0})).unwrap();
    let loaded = stroke_sizes(&app);
    assert_eq!(loaded, (1..=12).map(|size| size as f32).collect::<Vec<_>>(), "every stroke of the file loads, in order");

    let id = open(&mut app, None).unwrap();
    assert_eq!(draft(&app, id).style.instances(EffectKind::Stroke).count(), loaded.len(), "the dialog shows every stroke");
    let spec = stroke_spec();
    assert!(!draft(&app, id).can_add(&spec), "past ten, the Stroke rows' + is greyed");
    edit(&mut app, id, |draft| assert!(draft.try_add_instance(&spec).is_none(), "and adds nothing"));
    ok(&mut app, id);

    assert_eq!(stroke_sizes(&app), loaded, "OK keeps every stroke, in order");
}

#[test]
fn at_ten_strokes_the_dialog_adds_none_and_removing_one_allows_one_more() {
    let mut app = app_with_strokes(10);
    // Layer > Layer Style > Stroke... opens on the first stroke and adds none.
    let id = open(&mut app, Some("stroke")).unwrap();
    assert_eq!(draft(&app, id).style.instances(EffectKind::Stroke).count(), 10);
    let spec = stroke_spec();
    assert!(!draft(&app, id).can_add(&spec), "at ten, the Stroke rows' + is greyed");
    edit(&mut app, id, |draft| assert!(draft.try_add_instance(&spec).is_none(), "the + adds nothing at ten"));
    assert_eq!(draft(&app, id).style.instances(EffectKind::Stroke).count(), 10);

    // Other kinds are not limited by the Stroke limit.
    let shadow = specs(&blend_keys(), &Map::new(), 120.0).into_iter().find(|spec| spec.kind == EffectKind::InnerShadow).unwrap();
    edit(&mut app, id, |draft| assert!(draft.try_add_instance(&shadow).is_some(), "another kind still adds next to ten strokes"));

    let last = draft(&app, id).style.instances(EffectKind::Stroke).last().unwrap();
    edit(&mut app, id, |draft| draft.remove_instance(last));
    assert!(draft(&app, id).can_add(&spec), "with nine, + is enabled again");
    edit(&mut app, id, |draft| assert!(draft.try_add_instance(&spec).is_some(), "and adds one"));
    ok(&mut app, id);

    // OK applies the dialog's edits: the tenth stroke is gone, the nine before it stay in order, and
    // the added stroke and Inner Shadow reach the layer.
    let sizes = stroke_sizes(&app);
    assert_eq!(sizes.len(), 10, "OK applies the ten strokes: {sizes:?}");
    assert_eq!(sizes[..9], [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0], "the nine kept strokes stay, in order");
    let state = app.session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    assert!(layer.effects.items.iter().any(|e| matches!(e, Effect::InnerShadow(_))), "OK applies the Inner Shadow added next to ten strokes");
}
