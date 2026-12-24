//! #14891: the Layer Style dialog adds at most ten Drop Shadows to a layer, as in Photoshop. The
//! limit is craft-libs' (`EffectSpec::max_instances`, used by the hosted dialog's `+`, `+` key and
//! row clicks). These tests guard PhotoCraft's side: the specs it hands the dialog keep the limit,
//! its fx menu path adds no eleventh, and a layer that already has more keeps them all.
use serde_json::json;

use super::tests::{EffectKind, EffectSpec, app_with_layer, draft, edit, ok};
use super::*;

/// An app whose layer has `n` Drop Shadows: up to ten added through the engine, which adds no more (#26504), and the
/// rest put on the layer as a file or an older script can carry them.
fn app_with_shadows(n: usize) -> Box<PhotocraftApp> {
    let mut app = app_with_layer(64);
    for i in 0..n.min(10) {
        app.run("layer.layerStyle.dropShadow", json!({"distance": i + 1, "add": i > 0})).unwrap();
    }
    if n > 10 {
        app.session
            .edit("Load", |doc, active| {
                let layer = doc.layer_mut(active.unwrap()).unwrap();
                let shadow = layer.effects.items.iter().find(|e| matches!(e, Effect::DropShadow(_))).unwrap().clone();
                layer.effects.items.extend(std::iter::repeat_n(shadow, n - 10));
                Ok(())
            })
            .unwrap();
    }
    app
}

fn layer_shadows(app: &PhotocraftApp) -> usize {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().effects.items.iter().filter(|e| matches!(e, Effect::DropShadow(_))).count()
}

/// The spec of `kind` the dialog opens with: PhotoCraft's own, after its blend keys, user defaults
/// and last committed values.
fn spec_of(app: &PhotocraftApp, kind: EffectKind) -> EffectSpec {
    let light = app.session.active().unwrap().doc.global_light.angle;
    dialog_specs(app, light).into_iter().find(|s| s.kind == kind).expect("the dialog has a page for the kind")
}

/// Layer › Layer Style › Drop Shadow… (and the fx menu) on a layer with ten adds none: `open` goes
/// to the existing instances instead of adding.
#[test]
fn fx_menu_adds_no_eleventh_drop_shadow() {
    let mut app = app_with_shadows(10);
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    assert_eq!(draft(&app, id).style.instances(EffectKind::DropShadow).count(), 10);
    ok(&mut app, id);
    assert_eq!(layer_shadows(&app), 10);
}

/// The Drop Shadow spec PhotoCraft builds keeps the framework's limit of ten, so the dialog's `+`
/// is greyed at ten and adds nothing.
#[test]
fn photocraft_drop_shadow_spec_stops_at_ten() {
    let mut app = app_with_shadows(9);
    let spec = spec_of(&app, EffectKind::DropShadow);
    assert_eq!(spec.max_instances, Some(10));
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    assert!(draft(&app, id).can_add(&spec), "nine leave room for one more");
    edit(&mut app, id, |d| assert!(d.try_add_instance(&spec).is_some()));
    assert!(!draft(&app, id).can_add(&spec), "the + is greyed at ten");
    edit(&mut app, id, |d| assert!(d.try_add_instance(&spec).is_none()));
    assert_eq!(draft(&app, id).style.instances(EffectKind::DropShadow).count(), 10);
    ok(&mut app, id);
    assert_eq!(layer_shadows(&app), 10, "OK keeps all ten");
}

/// A file with more than ten keeps them all through opening the dialog and OK; only adding stops.
#[test]
fn more_than_ten_drop_shadows_are_kept() {
    let mut app = app_with_shadows(12);
    let spec = spec_of(&app, EffectKind::DropShadow);
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    assert_eq!(draft(&app, id).style.instances(EffectKind::DropShadow).count(), 12, "all twelve load into the dialog");
    edit(&mut app, id, |d| assert!(d.try_add_instance(&spec).is_none()));
    ok(&mut app, id);
    assert_eq!(layer_shadows(&app), 12, "no instance is dropped on OK");
}

/// The limit is the Drop Shadow's (and the Stroke's, which has its own issue); the other
/// multi-instance kinds add on at twelve.
#[test]
fn other_kinds_are_not_limited() {
    let mut app = app_with_shadows(10);
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    for kind in [EffectKind::InnerShadow, EffectKind::ColorOverlay, EffectKind::GradientOverlay] {
        let spec = spec_of(&app, kind);
        assert_eq!(spec.max_instances, None, "{kind:?}");
        for _ in 0..12 {
            edit(&mut app, id, |d| assert!(d.try_add_instance(&spec).is_some(), "{kind:?}"));
        }
        assert_eq!(draft(&app, id).style.instances(kind).count(), 12, "{kind:?}");
        assert!(draft(&app, id).can_add(&spec), "{kind:?}");
    }
}
