//! #9805: the Layer Style dialog's OK, recorded by the reference application as a Set of the
//! layer's effects, loads as a step that plays the recorded effects and saves back.
use super::*;
use crate::actions_cmds::ActionsExt;
use photocraft_doc::Effect;

fn rgb(r: f64, g: f64, b: f64) -> D {
    D::Descriptor(desc("RGBC").with("Rd  ", D::Double(r)).with("Grn ", D::Double(g)).with("Bl  ", D::Double(b)))
}

/// A Drop Shadow as the dialog records it, straight down (`lagl` 90 without global light).
fn drop_shadow(distance: f64, size: f64) -> Descriptor {
    desc("DrSh")
        .with("enab", D::Boolean(true))
        .with("present", D::Boolean(true))
        .with("showInDialog", D::Boolean(true))
        .with("Md  ", enm("BlnM", "Mltp"))
        .with("Clr ", rgb(0.0, 0.0, 255.0))
        .with("Opct", pct(100.0))
        .with("uglg", D::Boolean(false))
        .with("lagl", D::UnitFloat { unit: *b"#Ang", value: 90.0 })
        .with("Dstn", px(distance))
        .with("Ckmt", pct(100.0))
        .with("blur", px(size))
        .with("Nose", pct(0.0))
        .with("AntA", D::Boolean(false))
        .with("layerConceals", D::Boolean(true))
}

fn stroke() -> Descriptor {
    desc("FrFX")
        .with("enab", D::Boolean(true))
        .with("present", D::Boolean(true))
        .with("Styl", enm("FStl", "OutF"))
        .with("PntT", enm("FrFl", "SClr"))
        .with("Md  ", enm("BlnM", "Nrml"))
        .with("Opct", pct(100.0))
        .with("Sz  ", px(3.0))
        .with("Clr ", rgb(0.0, 255.0, 0.0))
}

fn effects(items: Vec<(&str, Descriptor)>) -> Descriptor {
    let mut fx = desc("Lefx").with("Scl ", pct(100.0));
    for (key, d) in items {
        fx = fx.with(key, D::Descriptor(d));
    }
    fx
}

fn effects_set(layer: ReferenceItem, fx: Descriptor) -> Descriptor {
    let r = vec![ReferenceItem::Property { class: class("Prpr"), key: Id::new("Lefx") }, layer];
    desc("null").with("null", D::Reference(r)).with("T   ", D::Descriptor(fx))
}

fn target() -> ReferenceItem {
    ReferenceItem::Enumerated { class: class("Lyr "), type_id: Id::new("Ordn"), value: Id::new("Trgt") }
}

fn atn_file(d: Descriptor) -> Vec<u8> {
    let item = AtnItem { event: AtnEvent::Code(*b"setd"), dictionary: b"Set".to_vec(), descriptor: Some(d), ..Default::default() };
    let action = AtnAction { name: UnicodeString::new_nul("A"), items: vec![item], ..Default::default() };
    atn::write(&AtnFile { name: UnicodeString::new_nul("Styles"), actions: vec![action], ..Default::default() }).unwrap()
}

fn load(s: &mut Session, d: Descriptor) -> Value {
    s.execute("actions.load", json!({"data": photocraft_paint::tile::b64_encode(&atn_file(d))})).unwrap()
}

/// A 40×300 white document with a red 20×20 square on a layer of its own, the active one.
fn square_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Square"})).unwrap();
    crate::tests::fill_active(&mut s, Some(photocraft_geom::Rect::new(10, 0, 30, 20)), "#ff0000");
    s
}

fn layer_effects(s: &Session, name: &str) -> Vec<Effect> {
    let doc = &s.active().unwrap().doc;
    doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.effects.items.clone()
}

fn composite_at(s: &Session, x: i32, y: i32) -> Vec<f32> {
    crate::file_cmds::flattened(&s.active().unwrap().doc, photocraft_color::PixelFormat::RGBA8).pixel(x, y)
}

fn saved_set(s: &mut Session) -> Descriptor {
    let r = s.execute("actions.save", json!({"action": "A"})).unwrap();
    assert_eq!(r["skipped"], json!([]), "{r}");
    let saved = atn::parse(&photocraft_paint::tile::b64_decode(r["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(saved.actions[0].items.len(), 1);
    assert_eq!(saved.actions[0].items[0].event.id(), "setd");
    saved.actions[0].items[0].descriptor.clone().unwrap()
}

/// The issue's recording: a 255 px Drop Shadow plays with that distance, draws the shadow 255 px
/// below the square, and saves back as the recorded Set.
#[test]
fn a_recorded_drop_shadow_loads_plays_and_saves_back() {
    let set = effects_set(target(), effects(vec![("DrSh", drop_shadow(255.0, 0.0))]));
    let mut s = square_doc();
    let loaded = load(&mut s, set.clone());
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    assert_eq!(s.actions().list.actions()[0].steps[0].command, "layer.layerStyle.replace");
    let below = (20, 265);
    let before = composite_at(&s, below.0, below.1);
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let fx = layer_effects(&s, "Square");
    let [Effect::DropShadow(shadow)] = fx.as_slice() else { panic!("{fx:?}") };
    assert_eq!(shadow.distance, 255.0);
    let after = composite_at(&s, below.0, below.1);
    // White before; the blue shadow takes red and green out where it falls.
    assert!(after[0] < before[0] && after[1] < before[1], "{before:?} -> {after:?}");
    // Not beside it: the shadow goes straight down.
    assert_eq!(composite_at(&s, 2, below.1), before);
    assert_eq!(saved_set(&mut s), set);
}

/// A Set replaces the named layer's effects with the recorded ones, whichever layer is active.
#[test]
fn a_set_on_a_named_layer_replaces_its_effects() {
    let named = ReferenceItem::Name { class: class("Lyr "), name: UnicodeString::new_nul("Square") };
    let set = effects_set(named, effects(vec![("DrSh", drop_shadow(12.0, 4.0)), ("FrFX", stroke())]));
    let mut s = square_doc();
    s.execute("layer.layerStyle.outerGlow", json!({})).unwrap();
    assert!(matches!(layer_effects(&s, "Square").as_slice(), [Effect::OuterGlow(_)]));
    s.execute("layer.new.layer", json!({"name": "Other"})).unwrap();
    let loaded = load(&mut s, set.clone());
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let fx = layer_effects(&s, "Square");
    assert_eq!(fx.len(), 2, "{fx:?}");
    assert!(fx.iter().any(|e| matches!(e, Effect::DropShadow(d) if d.distance == 12.0)), "{fx:?}");
    assert!(fx.iter().any(|e| matches!(e, Effect::Stroke(_))), "{fx:?}");
    assert!(layer_effects(&s, "Other").is_empty());
    assert_eq!(saved_set(&mut s), set);
}

/// An edited step saves the effects it now plays, and that file plays the same.
#[test]
fn an_edited_step_saves_its_new_effects() {
    let set = effects_set(target(), effects(vec![("DrSh", drop_shadow(255.0, 0.0))]));
    let mut s = square_doc();
    load(&mut s, set.clone());
    let mut step = s.actions().list.actions()[0].steps[0].clone();
    step.params["effects"][0]["fx"]["DropShadow"]["distance"] = json!(40.0);
    assert_eq!(step.params["effects"][0]["fx"]["DropShadow"]["distance"], json!(40.0), "{}", step.params);
    let action = crate::actions_cmds::Action::new("A", vec![step]);
    let (bytes, skipped) = export("Set", &[&action], &[], false).unwrap();
    assert!(skipped.is_empty());
    let saved = atn::parse(&bytes).unwrap().actions[0].items[0].descriptor.clone().unwrap();
    assert_ne!(saved, set);
    let mut s = square_doc();
    load(&mut s, saved);
    s.execute("actions.play", json!({"action": "A"})).unwrap();
    let fx = layer_effects(&s, "Square");
    assert!(matches!(fx.as_slice(), [Effect::DropShadow(d)] if d.distance == 40.0), "{fx:?}");
}

/// Sets the step could not play as recorded stay the reference application's step.
#[test]
fn sets_the_step_cannot_play_stay_kept_steps() {
    let shadow = || ("DrSh", drop_shadow(10.0, 2.0));
    let mut scaled_fx = desc("Lefx").with("Scl ", pct(50.0));
    scaled_fx.items.extend(effects(vec![shadow()]).items.into_iter().filter(|(k, _)| !k.is("Scl ")));
    let switched_off = effects(vec![shadow()]).with("masterFXSwitch", D::Boolean(false));
    let unknown = effects(vec![shadow()]).with("Zzzz", D::Boolean(true));
    let not_an_effect = desc("Lefx").with("Scl ", pct(100.0)).with("DrSh", D::Integer(3));
    let channel = ReferenceItem::Enumerated { class: class("Chnl"), type_id: Id::new("Ordn"), value: Id::new("Trgt") };
    let cases = [
        effects_set(target(), scaled_fx),
        effects_set(target(), switched_off),
        effects_set(target(), unknown),
        effects_set(target(), not_an_effect),
        effects_set(channel, effects(vec![shadow()])),
        effects_set(target(), effects(vec![shadow()])).with("Zzzz", D::Boolean(true)),
    ];
    for d in cases {
        let imp = import(&atn_file(d.clone())).unwrap();
        assert_eq!(imp.actions[0].steps[0].command, PHOTOSHOP_STEP, "{d:?}");
    }
}

/// The recorded master switch plays too: a Set recorded with the effects on shows them on a layer
/// whose "Effects" eye was off.
#[test]
fn the_recorded_master_switch_shows_the_effects() {
    let set = effects_set(target(), effects(vec![("DrSh", drop_shadow(255.0, 0.0))]).with("masterFXSwitch", D::Boolean(true)));
    let mut s = square_doc();
    s.execute("layer.layerStyle.outerGlow", json!({})).unwrap();
    s.execute("layer.setEffectsVisible", json!({"visible": false})).unwrap();
    let below = (20, 265);
    let before = composite_at(&s, below.0, below.1);
    let loaded = load(&mut s, set.clone());
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let doc = &s.active().unwrap().doc;
    let square = doc.walk().into_iter().find(|(_, _, l)| l.name == "Square").unwrap().2;
    assert!(square.effects.enabled, "the recorded switch is on");
    let after = composite_at(&s, below.0, below.1);
    assert!(after[0] < before[0] && after[1] < before[1], "{before:?} -> {after:?}");
    assert_eq!(saved_set(&mut s), set);
}

/// A recorded pattern Stroke whose pattern only the library holds copies it into the document,
/// so the stroke draws it.
#[test]
fn a_pattern_stroke_from_the_library_draws() {
    let mut s = square_doc();
    let bricks = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().clone();
    assert!(!s.active().unwrap().doc.patterns.iter().any(|p| p.id == bricks.id));
    let text = |t: &str| D::Text(UnicodeString::new_nul(t));
    let pattern_stroke = desc("FrFX")
        .with("enab", D::Boolean(true))
        .with("present", D::Boolean(true))
        .with("Styl", enm("FStl", "OutF"))
        .with("PntT", enm("FrFl", "Ptrn"))
        .with("Md  ", enm("BlnM", "Nrml"))
        .with("Opct", pct(100.0))
        .with("Sz  ", px(3.0))
        .with("Ptrn", D::Descriptor(desc("Ptrn").with("Nm  ", text(&bricks.name)).with("Idnt", text(&bricks.id))));
    let set = effects_set(target(), effects(vec![("FrFX", pattern_stroke)]));
    let loaded = load(&mut s, set);
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    // Inside the 3 px stroke, just below the square.
    let at = (20, 21);
    let before = composite_at(&s, at.0, at.1);
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let fx = layer_effects(&s, "Square");
    assert!(matches!(fx.as_slice(), [Effect::Stroke(st)] if matches!(st.paint, photocraft_doc::FxPaint::Pattern { .. })), "{fx:?}");
    assert!(s.active().unwrap().doc.patterns.iter().any(|p| p.id == bricks.id), "the pattern is in the document");
    let after = composite_at(&s, at.0, at.1);
    // White before; no Bricks pixel is white.
    assert!(after[2] < before[2], "{before:?} -> {after:?}");
}

/// A glow with pattern paint has no place in the effects descriptor (it would load back as a white
/// glow), so the step is not saved; the same glow with a colour is.
#[test]
fn a_glow_with_pattern_paint_is_not_saved() {
    let set = effects_set(target(), effects(vec![("DrSh", drop_shadow(255.0, 0.0))]));
    let mut s = square_doc();
    load(&mut s, set);
    let step = s.actions().list.actions()[0].steps[0].clone();
    let with_glow = |paint: photocraft_doc::FxPaint| {
        let mut glow = crate::layer_style::effect_from_params("outerGlow", &json!({})).unwrap();
        let Effect::OuterGlow(g) = &mut glow else { panic!("not a glow") };
        g.paint = paint;
        let mut step = step.clone();
        step.params["effects"] = json!([{"kind": "outerGlow", "params": {}, "fx": serde_json::to_value(&glow).unwrap()}]);
        crate::actions_cmds::Action::new("A", vec![step])
    };
    let colour = with_glow(photocraft_doc::FxPaint::Color(photocraft_color::Color::rgb(1.0, 1.0, 0.0)));
    assert!(export("Set", &[&colour], &[], false).is_ok());
    let pattern = with_glow(photocraft_doc::FxPaint::Pattern { name: "Bricks".into(), id: "bricks".into(), scale: 1.0 });
    assert!(export("Set", &[&pattern], &[], false).is_err());
}

/// An edited step from a Set that recorded no master switch saves none either, so the saved file
/// still keeps the layer's "Effects" eye as the step did.
#[test]
fn an_edited_step_without_the_switch_saves_none() {
    let set = effects_set(target(), effects(vec![("DrSh", drop_shadow(255.0, 0.0))]));
    let mut s = square_doc();
    load(&mut s, set);
    let mut step = s.actions().list.actions()[0].steps[0].clone();
    assert!(step.params.get("effectsVisible").is_none(), "{}", step.params);
    step.params["effects"][0]["fx"]["DropShadow"]["distance"] = json!(40.0);
    let action = crate::actions_cmds::Action::new("A", vec![step]);
    let (bytes, _) = export("Set", &[&action], &[], false).unwrap();
    let saved = atn::parse(&bytes).unwrap().actions[0].items[0].descriptor.clone().unwrap();
    let Some(D::Descriptor(fx)) = saved.get("T   ") else { panic!("{saved:?}") };
    assert!(fx.get("masterFXSwitch").is_none(), "{fx:?}");
    let mut s = square_doc();
    s.execute("layer.layerStyle.outerGlow", json!({})).unwrap();
    s.execute("layer.setEffectsVisible", json!({"visible": false})).unwrap();
    let loaded = load(&mut s, saved);
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    // The step played: the edited shadow replaced the glow, while the eye stays off.
    let fx = layer_effects(&s, "Square");
    assert!(matches!(fx.as_slice(), [Effect::DropShadow(d)] if d.distance == 40.0), "{fx:?}");
    let doc = &s.active().unwrap().doc;
    let square = doc.walk().into_iter().find(|(_, _, l)| l.name == "Square").unwrap().2;
    assert!(!square.effects.enabled, "the layer's switch is kept");
}

/// A pattern Stroke whose pattern no document or library holds would draw nothing, so the Set
/// stops instead of replacing the layer's effects with an incomplete style.
#[test]
fn a_pattern_stroke_installed_nowhere_stops_the_set() {
    let mut s = square_doc();
    s.execute("layer.layerStyle.outerGlow", json!({})).unwrap();
    let mut st = crate::layer_style::effect_from_params("stroke", &json!({})).unwrap();
    let Effect::Stroke(stroke) = &mut st else { panic!("not a stroke") };
    stroke.paint = photocraft_doc::FxPaint::Pattern { name: "Nowhere".into(), id: "foreign-id".into(), scale: 1.0 };
    let (_, set) = foreign_bricks_set(&s, st);
    let loaded = load(&mut s, set);
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    let played = s.execute("actions.play", json!({"action": "A"}));
    assert!(played.as_ref().is_err() || played.as_ref().is_ok_and(|r| r.get("failed").is_some()), "{played:?}");
    assert!(matches!(layer_effects(&s, "Square").as_slice(), [Effect::OuterGlow(_)]), "the layer's effects stay");
}

/// The Layer Style dialog carries a pattern Stroke back as it loaded: a document pattern its
/// reference finds by name stays its pattern, even where the library holds a different pattern
/// under the reference's id.
#[test]
fn a_stroke_snapshot_keeps_its_document_pattern() {
    let mut s = square_doc();
    let bricks = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().clone();
    let other = s.patterns.items.iter().find(|p| p.surface != bricks.surface).unwrap().clone();
    let mine = photocraft_doc::Pattern { id: "mine-id".into(), name: "Mine".into(), ..other };
    s.edit("Pattern fixture", |doc, _| {
        doc.patterns.push(mine.clone());
        Ok(())
    })
    .unwrap();
    let mut st = crate::layer_style::effect_from_params("stroke", &json!({})).unwrap();
    let Effect::Stroke(stroke) = &mut st else { panic!("not a stroke") };
    stroke.paint = photocraft_doc::FxPaint::Pattern { name: "Mine".into(), id: bricks.id.clone(), scale: 1.0 };
    let layer = s.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == "Square").unwrap().2.id;
    let entry = json!({"kind": "stroke", "params": {}, "fx": serde_json::to_value(&st).unwrap()});
    s.execute("layer.layerStyle.replace", json!({"layer": layer.0, "effects": [entry]})).unwrap();
    let fx = layer_effects(&s, "Square");
    let [Effect::Stroke(stroke)] = fx.as_slice() else { panic!("{fx:?}") };
    let photocraft_doc::FxPaint::Pattern { name, id, .. } = &stroke.paint else { panic!("{stroke:?}") };
    let doc = &s.active().unwrap().doc;
    let drawn = photocraft_doc::pattern::find(&doc.patterns, id, name).expect("the stroke's pattern is in the document");
    assert_eq!(drawn.surface, mine.surface, "the stroke still draws the document's pattern");
    assert!(!doc.patterns.iter().any(|p| p.surface == bricks.surface), "the library pattern is not copied in");
}

/// A stroke the layer already holds, naming a pattern installed nowhere, still goes back through
/// the dialog: the edit keeps its reference as it was.
#[test]
fn a_held_stroke_with_a_missing_pattern_still_saves() {
    let mut s = square_doc();
    let mut st = crate::layer_style::effect_from_params("stroke", &json!({})).unwrap();
    let Effect::Stroke(stroke) = &mut st else { panic!("not a stroke") };
    stroke.paint = photocraft_doc::FxPaint::Pattern { name: "Nowhere".into(), id: "foreign-id".into(), scale: 1.0 };
    let layer = s.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == "Square").unwrap().2.id;
    s.edit("Stroke fixture", |doc, _| {
        doc.layer_mut(layer).unwrap().effects.items = vec![st.clone()];
        Ok(())
    })
    .unwrap();
    let entry = json!({"kind": "stroke", "params": {"size": 5.0}, "fx": serde_json::to_value(&st).unwrap()});
    s.execute("layer.layerStyle.replace", json!({"layer": layer.0, "effects": [entry]})).unwrap();
    let fx = layer_effects(&s, "Square");
    assert!(matches!(fx.as_slice(), [Effect::Stroke(st)] if matches!(&st.paint, photocraft_doc::FxPaint::Pattern { id, .. } if id == "foreign-id")), "{fx:?}");
}

/// The Bricks pattern the library holds, and a Set whose one effect is the one the caller passes
/// (the callers name Bricks by its name and an id that no installed pattern has, as a pattern
/// recorded on another machine is named, or a pattern installed nowhere).
fn foreign_bricks_set(s: &Session, effect: Effect) -> (photocraft_doc::Pattern, Descriptor) {
    let bricks = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().clone();
    assert!(!s.patterns.items.iter().any(|p| p.id == "foreign-id"));
    let mut fx = photocraft_io::effects_map::effects_descriptor(true, &[effect]);
    fx.class_id = Id::new("Lefx");
    (bricks, effects_set(target(), fx))
}

/// A recorded Pattern Overlay whose id is foreign plays the pattern its name names.
#[test]
fn a_pattern_overlay_with_a_foreign_id_plays_by_name() {
    let mut s = square_doc();
    let mut overlay = crate::layer_style::effect_from_params("patternOverlay", &json!({})).unwrap();
    let Effect::PatternOverlay { name, id, .. } = &mut overlay else { panic!("not an overlay") };
    let bricks_name = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().name.clone();
    *name = bricks_name;
    *id = "foreign-id".into();
    let (bricks, set) = foreign_bricks_set(&s, overlay);
    let loaded = load(&mut s, set);
    assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let fx = layer_effects(&s, "Square");
    assert!(matches!(fx.as_slice(), [Effect::PatternOverlay { id, .. }] if *id == bricks.id), "{fx:?}");
}

/// A pattern Stroke found by name names the pattern it found, so renaming that pattern keeps it.
#[test]
fn a_pattern_stroke_found_by_name_names_the_found_pattern() {
    let mut s = square_doc();
    let bricks_name = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().name.clone();
    let mut st = crate::layer_style::effect_from_params("stroke", &json!({})).unwrap();
    let Effect::Stroke(stroke) = &mut st else { panic!("not a stroke") };
    stroke.paint = photocraft_doc::FxPaint::Pattern { name: bricks_name, id: "foreign-id".into(), scale: 1.0 };
    let (bricks, set) = foreign_bricks_set(&s, st);
    load(&mut s, set);
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let fx = layer_effects(&s, "Square");
    let [Effect::Stroke(stroke)] = fx.as_slice() else { panic!("{fx:?}") };
    let photocraft_doc::FxPaint::Pattern { id, .. } = &stroke.paint else { panic!("{stroke:?}") };
    assert_eq!(*id, bricks.id);
}

/// A library pattern found by name whose id a different document pattern holds is copied in
/// under an id of its own, so the effect draws the pattern it found, not the document's.
#[test]
fn a_pattern_found_by_name_does_not_take_a_document_pattern_with_its_id() {
    let mut s = square_doc();
    let bricks_name = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().name.clone();
    let mut st = crate::layer_style::effect_from_params("stroke", &json!({})).unwrap();
    let Effect::Stroke(stroke) = &mut st else { panic!("not a stroke") };
    stroke.paint = photocraft_doc::FxPaint::Pattern { name: bricks_name, id: "foreign-id".into(), scale: 1.0 };
    let (bricks, set) = foreign_bricks_set(&s, st);
    // A different pattern, named otherwise, under the library pattern's id.
    let other = s.patterns.items.iter().find(|p| p.surface != bricks.surface && p.display_name() != "Bricks").unwrap().clone();
    let old = photocraft_doc::Pattern { id: bricks.id.clone(), name: "Old".into(), ..other };
    s.edit("Pattern fixture", |doc, _| {
        doc.patterns.push(old.clone());
        Ok(())
    })
    .unwrap();
    load(&mut s, set);
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let fx = layer_effects(&s, "Square");
    let [Effect::Stroke(stroke)] = fx.as_slice() else { panic!("{fx:?}") };
    let photocraft_doc::FxPaint::Pattern { id, .. } = &stroke.paint else { panic!("{stroke:?}") };
    let doc = &s.active().unwrap().doc;
    let drawn = photocraft_doc::pattern::find(&doc.patterns, id, "").expect("the stroke's pattern is in the document");
    assert_eq!(drawn.surface, bricks.surface, "the stroke draws the pattern it found");
    assert!(doc.patterns.contains(&old), "the document's own pattern stays");
}

/// A noise gradient has no stops the effects reader keeps (it puts a black-to-white ramp in its
/// place), so a Set with one stays the reference application's step; a stop gradient plays.
#[test]
fn a_set_with_a_noise_gradient_stays_a_kept_step() {
    let gradient_overlay = |grad: Descriptor| {
        desc("GrFl")
            .with("enab", D::Boolean(true))
            .with("present", D::Boolean(true))
            .with("Md  ", enm("BlnM", "Nrml"))
            .with("Opct", pct(100.0))
            .with("Grad", D::Descriptor(grad))
    };
    let red = || D::List(vec![D::Double(100.0), D::Double(0.0), D::Double(0.0), D::Double(0.0)]);
    let noise = desc("Grdn").with("GrdF", enm("GrdF", "ClNs")).with("ClrS", enm("ClrS", "RGBC")).with("Mnm ", red()).with("Mxm ", red());
    let stop = |at: f64, c: D| {
        D::Descriptor(desc("Clrt").with("Clr ", c).with("Type", enm("Clry", "UsrS")).with("Lctn", D::Integer(at as i32)).with("Mdpn", D::Integer(50)))
    };
    let stops = desc("Grdn").with("GrdF", enm("GrdF", "CstS")).with("Clrs", D::List(vec![stop(0.0, rgb(255.0, 0.0, 0.0)), stop(4096.0, rgb(0.0, 0.0, 255.0))]));
    let glow = |grad: Descriptor| desc("OrGl").with("enab", D::Boolean(true)).with("present", D::Boolean(true)).with("Grad", D::Descriptor(grad));
    let mut gradient_stroke = stroke().with("Grad", D::Descriptor(noise.clone()));
    gradient_stroke.items.retain(|(k, _)| !k.is("PntT"));
    let gradient_stroke = gradient_stroke.with("PntT", enm("FrFl", "GrFl"));
    for (key, effect) in [("GrFl", gradient_overlay(noise.clone())), ("OrGl", glow(noise.clone())), ("FrFX", gradient_stroke)] {
        let imp = import(&atn_file(effects_set(target(), effects(vec![(key, effect)])))).unwrap();
        assert_eq!(imp.actions[0].steps[0].command, PHOTOSHOP_STEP, "{key}");
    }
    // A solid-colour stroke that also carries a noise gradient it does not paint with plays.
    let imp = import(&atn_file(effects_set(target(), effects(vec![("FrFX", stroke().with("Grad", D::Descriptor(noise.clone())))])))).unwrap();
    assert_eq!(imp.actions[0].steps[0].command, "layer.layerStyle.replace");
    let imp = import(&atn_file(effects_set(target(), effects(vec![("GrFl", gradient_overlay(stops.clone()))])))).unwrap();
    assert_eq!(imp.actions[0].steps[0].command, "layer.layerStyle.replace");
    // A noise gradient the reader never reads does not keep the step: an effect marked not
    // present, a single key beside its kind's list, a list entry marked not present.
    let absent = |mut d: Descriptor| {
        d.items.retain(|(k, _)| !k.is("present"));
        d.with("present", D::Boolean(false))
    };
    let beside_absent_glow = effects(vec![("DrSh", drop_shadow(10.0, 0.0)), ("OrGl", absent(glow(noise.clone())))]);
    let beside_list =
        effects(vec![("GrFl", gradient_overlay(noise.clone()))]).with("gradientFillMulti", D::List(vec![D::Descriptor(gradient_overlay(stops.clone()))]));
    let absent_in_list =
        effects(vec![]).with("gradientFillMulti", D::List(vec![D::Descriptor(gradient_overlay(stops)), D::Descriptor(absent(gradient_overlay(noise)))]));
    for (case, fx) in [("absent glow", beside_absent_glow), ("single beside list", beside_list), ("absent list entry", absent_in_list)] {
        let imp = import(&atn_file(effects_set(target(), fx))).unwrap();
        assert_eq!(imp.actions[0].steps[0].command, "layer.layerStyle.replace", "{case}");
    }
}

/// A pattern Stroke naming `name` and `id`, switched on or off.
fn named_stroke(name: &str, id: &str, enabled: bool) -> Effect {
    let mut st = crate::layer_style::effect_from_params("stroke", &json!({})).unwrap();
    let Effect::Stroke(stroke) = &mut st else { panic!("not a stroke") };
    stroke.paint = photocraft_doc::FxPaint::Pattern { name: name.into(), id: id.into(), scale: 1.0 };
    stroke.common.enabled = enabled;
    st
}

/// What playing the only action reports, failure included, as text.
fn play_report(s: &mut Session) -> String {
    format!("{:?}", s.execute("actions.play", json!({"action": "A"})))
}

/// A switched-off pattern Stroke whose pattern is installed nowhere draws nothing either way: the
/// Set plays and the reference stays as recorded.
#[test]
fn a_disabled_pattern_stroke_installed_nowhere_plays() {
    let mut s = square_doc();
    let (_, set) = foreign_bricks_set(&s, named_stroke("Nowhere", "foreign-id", false));
    load(&mut s, set);
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let fx = layer_effects(&s, "Square");
    let [Effect::Stroke(stroke)] = fx.as_slice() else { panic!("{fx:?}") };
    assert!(!stroke.common.enabled);
    assert!(matches!(&stroke.paint, photocraft_doc::FxPaint::Pattern { id, .. } if id == "foreign-id"), "{stroke:?}");
}

/// A recorded pattern Stroke finds the pattern with its recorded id before a document pattern
/// that only has the same name.
#[test]
fn a_recorded_stroke_finds_its_id_before_a_same_named_document_pattern() {
    let mut s = square_doc();
    let bricks = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().clone();
    let other = s.patterns.items.iter().find(|p| p.surface != bricks.surface).unwrap().clone();
    let mine = photocraft_doc::Pattern { id: "mine-id".into(), name: bricks.name.clone(), ..other };
    s.edit("Pattern fixture", |doc, _| {
        doc.patterns.push(mine.clone());
        Ok(())
    })
    .unwrap();
    let (_, set) = foreign_bricks_set(&s, named_stroke(&bricks.name, &bricks.id, true));
    load(&mut s, set);
    let played = s.execute("actions.play", json!({"action": "A"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let fx = layer_effects(&s, "Square");
    let [Effect::Stroke(stroke)] = fx.as_slice() else { panic!("{fx:?}") };
    let photocraft_doc::FxPaint::Pattern { id, .. } = &stroke.paint else { panic!("{stroke:?}") };
    let doc = &s.active().unwrap().doc;
    let drawn = doc.patterns.iter().find(|p| p.id == *id).expect("the stroke's pattern is in the document");
    assert_eq!(drawn.surface, bricks.surface, "the stroke draws the pattern with the recorded id");
}

/// An installed library pattern whose pixels cannot be read is reported with that reason, not as
/// a pattern that is not installed.
#[test]
fn an_unreadable_pattern_is_reported_as_such() {
    let mut s = square_doc();
    let bricks = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().clone();
    s.patterns.stored.insert(bricks.id.clone(), (bricks.width, bricks.height));
    let (_, set) = foreign_bricks_set(&s, named_stroke(&bricks.name, &bricks.id, true));
    load(&mut s, set);
    let report = play_report(&mut s);
    assert!(report.contains("not loaded"), "{report}");
    assert!(!report.contains("see pattern.list"), "{report}");
    assert!(layer_effects(&s, "Square").is_empty());
}

/// A library pattern too large to paint stops a recorded Stroke, as it does a Pattern Overlay.
#[test]
fn a_recorded_stroke_with_a_pattern_too_large_to_paint_stops() {
    let mut s = square_doc();
    let bricks = s.patterns.items.iter().find(|p| p.display_name() == "Bricks").unwrap().clone();
    let huge = photocraft_doc::Pattern { id: "huge-id".into(), name: "Huge".into(), width: 65536, height: 65536, ..bricks };
    s.patterns.items.push(huge);
    let (_, set) = foreign_bricks_set(&s, named_stroke("Huge", "huge-id", true));
    load(&mut s, set);
    let report = play_report(&mut s);
    assert!(report.contains("would paint nothing"), "{report}");
    assert!(layer_effects(&s, "Square").is_empty());
    assert!(s.active().unwrap().doc.patterns.is_empty());
}

/// Sets whose effects the reader would turn into something else stay the reference application's
/// step: a single effect beside an empty list of its kind, a gradient colour stop without a
/// colour, a colour that cannot be read and a number no effect holds.
#[test]
fn sets_that_would_play_differently_stay_kept_steps() {
    let text = |t: &str| D::Text(UnicodeString::new_nul(t));
    let replaced = |mut d: Descriptor, key: &str, value: D| {
        d.items.retain(|(k, _)| !k.is(key));
        d.with(key, value)
    };
    let with_stops = |mut d: Descriptor, stops: Vec<D>| {
        d.items.retain(|(k, _)| !k.is("Grad"));
        d.with("Grad", D::Descriptor(desc("Grdn").with("GrdF", enm("GrdF", "CstS")).with("Clrs", D::List(stops))))
    };
    let stop = |kind: &str, at: i32, clr: Option<D>| {
        let d = desc("Clrt").with("Type", enm("Clry", kind)).with("Lctn", D::Integer(at)).with("Mdpn", D::Integer(50));
        D::Descriptor(match clr {
            Some(c) => d.with("Clr ", c),
            None => d,
        })
    };
    let overlay = || desc("GrFl").with("enab", D::Boolean(true)).with("present", D::Boolean(true));
    let book_color = || D::Descriptor(desc("BkCl").with("Nm  ", text("Some book colour")));
    let mut gradient_stroke = replaced(stroke(), "PntT", enm("FrFl", "GrFl"));
    gradient_stroke = with_stops(gradient_stroke, vec![stop("FrgC", 0, None), stop("UsrS", 4096, Some(rgb(0.0, 0.0, 255.0)))]);
    let glow = with_stops(desc("OrGl").with("enab", D::Boolean(true)).with("present", D::Boolean(true)), vec![stop("BckC", 0, None)]);
    let cases = [
        ("empty list beside a single", effects(vec![("DrSh", drop_shadow(10.0, 2.0))]).with("dropShadowMulti", D::List(vec![]))),
        (
            "list without a present entry beside a single",
            effects(vec![("DrSh", drop_shadow(10.0, 2.0))])
                .with("dropShadowMulti", D::List(vec![D::Descriptor(replaced(drop_shadow(5.0, 1.0), "present", D::Boolean(false)))])),
        ),
        ("foreground gradient overlay", effects(vec![("GrFl", with_stops(overlay(), vec![stop("FrgC", 0, None), stop("BckC", 4096, None)]))])),
        ("foreground gradient stroke", effects(vec![("FrFX", gradient_stroke)])),
        ("background gradient glow", effects(vec![("OrGl", glow)])),
        ("unreadable shadow colour", effects(vec![("DrSh", replaced(drop_shadow(10.0, 2.0), "Clr ", book_color()))])),
        ("unreadable stroke colour", effects(vec![("FrFX", replaced(stroke(), "Clr ", D::Boolean(true)))])),
        ("distance beyond f32", effects(vec![("DrSh", drop_shadow(1e39, 2.0))])),
    ];
    for (case, fx) in cases {
        let imp = import(&atn_file(effects_set(target(), fx))).unwrap();
        assert_eq!(imp.actions[0].steps[0].command, PHOTOSHOP_STEP, "{case}");
    }
    // A readable colour stop plays, and so does a colour the effect does not use.
    let readable =
        effects(vec![("GrFl", with_stops(overlay(), vec![stop("UsrS", 0, Some(rgb(255.0, 0.0, 0.0))), stop("UsrS", 4096, Some(rgb(0.0, 0.0, 255.0)))]))]);
    let unused = effects(vec![("FrFX", replaced(replaced(stroke(), "PntT", enm("FrFl", "Ptrn")), "Clr ", book_color()))]);
    for (case, fx) in [("readable stops", readable), ("unused colour", unused)] {
        let imp = import(&atn_file(effects_set(target(), fx))).unwrap();
        assert_eq!(imp.actions[0].steps[0].command, "layer.layerStyle.replace", "{case}");
    }
}

/// The effects descriptor writer keeps 16 points of a custom contour, so a step that holds more is
/// not saved once its effects are written afresh; the loaded Set itself still saves back as it was.
#[test]
fn a_contour_of_more_than_sixteen_points_is_not_saved() {
    use photocraft_doc::{Contour, adjust::CurvePoint};
    let set = effects_set(target(), effects(vec![("DrSh", drop_shadow(255.0, 0.0))]));
    let mut s = square_doc();
    load(&mut s, set);
    let step = s.actions().list.actions()[0].steps[0].clone();
    let with_points = |count: usize| {
        let mut fx: Effect = serde_json::from_value(step.params["effects"][0]["fx"].clone()).unwrap();
        let Effect::DropShadow(shadow) = &mut fx else { panic!("not a shadow") };
        let points = (0..count).map(|i| CurvePoint { input: i as f32 / (count - 1) as f32, output: ((i * i) % 7) as f32 / 7.0 }).collect();
        shadow.contour = Contour::Custom { name: "Wavy".into(), points, corners: Vec::new() };
        let mut step = step.clone();
        step.params["effects"][0]["fx"] = serde_json::to_value(&fx).unwrap();
        crate::actions_cmds::Action::new("A", vec![step])
    };
    assert!(export("Set", &[&with_points(16)], &[], false).is_ok());
    assert!(export("Set", &[&with_points(40)], &[], false).is_err());
}
