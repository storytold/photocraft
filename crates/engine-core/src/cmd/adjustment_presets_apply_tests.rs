//! #27430: the Adjustments panel's presets. `adjustment.presets.apply` adds a Pass Through group of adjustment layers
//! in one history state, a selection becomes the group's mask, and a preset the document does not take is refused
//! and changes nothing; `adjustment.presets.list` reports the presets and what the document takes.

use photocraft_color::{BlendMode, ColorMode, PixelFormat};
use photocraft_doc::{Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::{APPLY, GROUPS, LIST, PRESETS, Preset, find, thumbnail, written_for_rgb};
use crate::channel_cmds::ChannelTarget;
use crate::{EngineError, Session};

/// A 32 x 32 document of `mode` and `depth` filled with a red.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute(
        "file.new",
        json!({"width": 32, "height": 32, "mode": mode, "depth": depth, "background": "backgroundColor", "backgroundColor": [0.8, 0.2, 0.1]}),
    )
    .unwrap();
    s
}

fn rgb() -> Session {
    session("rgb", 8)
}

/// The history's length and its last entry.
fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.entries().last().cloned())
}

fn top(s: &Session) -> &Layer {
    s.active().unwrap().doc.layers.last().unwrap()
}

fn apply(s: &mut Session, preset: &str) -> crate::Result<Value> {
    s.execute(APPLY, json!({"preset": preset}))
}

/// The presets `adjustment.presets.list` reports, as (id, available, reason).
fn listed(s: &mut Session) -> Vec<(String, bool, Option<String>)> {
    let out = s.execute(LIST, json!({})).unwrap();
    out["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["presets"].as_array().unwrap().clone())
        .map(|preset| (preset["id"].as_str().unwrap().to_string(), preset["available"].as_bool().unwrap(), preset["reason"].as_str().map(str::to_string)))
        .collect()
}

/// Whether the mask shows everything over the canvas.
fn white(layer: &Layer) -> bool {
    let mask = layer.mask.as_ref().expect("a layer mask");
    mask.enabled && [(0, 0), (16, 16), (31, 31)].into_iter().all(|(x, y)| mask.value(x, y) == 1.0)
}

/// The composite's colour at a pixel.
fn pixel(s: &Session, x: i32, y: i32) -> [f32; 3] {
    let doc = &s.active().unwrap().doc;
    let out = crate::pixels::composite_layers(doc, PixelFormat::RGBA8, None).unwrap().read_region(Rect::new(x, y, x + 1, y + 1));
    [out[0], out[1], out[2]]
}

#[test]
fn the_recipes_are_well_formed() {
    // `commands::find` reads the registry, which is empty until this crate's commands are installed.
    crate::install().unwrap();
    assert!((12..=18).contains(&PRESETS.len()));
    for (i, preset) in PRESETS.iter().enumerate() {
        assert!(GROUPS.contains(&preset.group), "{}: its group is listed", preset.id);
        assert!(PRESETS[..i].iter().all(|other| other.id != preset.id && other.title() != preset.title()), "{}: one id and one title", preset.id);
        assert!((1..=3).contains(&preset.steps.len()), "{}: one to three layers", preset.id);
        for (j, step) in preset.steps.iter().enumerate() {
            let params: Value = serde_json::from_str(step.params).unwrap_or_else(|e| panic!("{}: {e}", preset.id));
            assert!(params.is_object(), "{}: params are an object", preset.id);
            crate::adjust_params::from_command_params(step.kind, &params, None, ColorMode::Rgb).unwrap_or_else(|e| panic!("{} {}: {e}", preset.id, step.kind));
            assert!(
                crate::commands::find(&format!("layer.newAdjustmentLayer.{}", step.kind)).is_some(),
                "{}: {} is an adjustment layer kind",
                preset.id,
                step.kind
            );
            assert!(preset.steps[..j].iter().all(|other| other.kind != step.kind), "{}: each kind once", preset.id);
            assert_ne!(step.blend, BlendMode::PassThrough, "{}", preset.id);
        }
    }
    for group in GROUPS {
        assert!(super::in_group(group).count() >= 4, "{group}");
    }
    for blend in [BlendMode::Overlay, BlendMode::SoftLight, BlendMode::Screen, BlendMode::Multiply] {
        assert!(PRESETS.iter().any(|preset| preset.steps.iter().any(|step| step.blend == blend)), "{blend:?} is used");
    }
}

#[test]
fn apply_adds_the_group_above_the_active_layer_in_one_history_state_and_one_undo_removes_it() {
    let mut s = rgb();
    let before = s.active().unwrap().doc.clone();
    let (past, _) = history(&s);
    assert_ne!(s.active().unwrap().channel_view.target, ChannelTarget::LayerMask);

    let out = apply(&mut s, "tone.punch").unwrap();

    assert_eq!(history(&s), (past + 1, Some("Applied Preset Tone - Punch".to_string())));
    let state = s.active().unwrap();
    assert_eq!(state.doc.layers.len(), 2, "the group is directly above the active layer");
    let group = top(&s);
    assert_eq!(out["group"], json!(group.id.0));
    assert_eq!((group.name.as_str(), group.blend, group.opacity, group.clipped, group.visible), ("Tone - Punch", BlendMode::PassThrough, 1.0, false, true));
    assert!(matches!(&group.content, LayerContent::Group(g) if g.expanded && g.artboard.is_none()), "an expanded group");
    assert!(white(group), "the group's mask is white");
    assert_eq!(state.active_layer, Some(group.id), "the group is selected");
    assert_eq!(state.selected_layers(), [group.id]);
    assert_eq!(state.channel_view.target, ChannelTarget::LayerMask, "its mask is targeted");
    let children = group.children().unwrap();
    assert_eq!(children.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Brightness/Contrast 1", "Color and vibrance 1"]);
    assert_eq!(out["layers"], json!(children.iter().map(|l| l.id.0).collect::<Vec<_>>()));
    for child in children {
        assert!(matches!(child.content, LayerContent::Adjustment(_)));
        assert_eq!((child.blend, child.opacity, child.clipped), (BlendMode::Normal, 1.0, false), "{}", child.name);
        assert!(white(child), "{}: a white mask", child.name);
    }

    s.execute("edit.undo", json!({})).unwrap();
    let state = s.active().unwrap();
    assert_eq!(state.doc.layers, before.layers, "one undo removes the group and its layers");
    assert_eq!(history(&s).0, past);
    assert_ne!(state.channel_view.target, ChannelTarget::LayerMask, "and the mask is no longer the target");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::LayerMask, "redo targets the group's mask again");
}

#[test]
fn a_recipes_blend_mode_is_its_layers() {
    for (preset, blend) in [
        ("tone.softContrast", BlendMode::SoftLight),
        ("stylized.highKey", BlendMode::Screen),
        ("stylized.densePrint", BlendMode::Multiply),
        ("stylized.grit", BlendMode::Overlay),
    ] {
        let mut s = rgb();
        apply(&mut s, preset).unwrap();
        let group = top(&s);
        assert_eq!(group.blend, BlendMode::PassThrough, "{preset}");
        assert_eq!(group.children().unwrap()[0].blend, blend, "{preset}");
    }
}

#[test]
fn the_group_goes_above_an_open_group_not_into_it() {
    let mut s = rgb();
    let open = s.execute("layer.new.group", json!({})).unwrap()["layer"].as_u64().unwrap();
    apply(&mut s, "monochrome.plainGray").unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layers.len(), 3);
    assert_eq!(doc.layers[1].id, LayerId(open));
    assert!(doc.layers[1].children().unwrap().is_empty());
    assert_eq!(doc.layers[2].name, "Monochrome - Plain Gray");
}

#[test]
fn with_several_sibling_layers_selected_the_group_goes_above_the_top_one_as_new_group_does() {
    for lower_active in [true, false] {
        let mut s = rgb();
        let a = LayerId(s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap());
        let b = LayerId(s.execute("layer.new.layer", json!({"name": "B"})).unwrap()["layer"].as_u64().unwrap());
        let order = if lower_active { [b, a] } else { [a, b] };
        s.execute("layer.select", json!({"layers": [order[0].0, order[1].0]})).unwrap();
        apply(&mut s, "tone.punch").unwrap();
        let ids: Vec<LayerId> = s.active().unwrap().doc.layers.iter().map(|l| l.id).collect();
        assert_eq!(ids[1..3], [a, b], "the selected layers keep their order");
        assert_eq!(ids.len(), 4);
        assert_eq!(s.active().unwrap().doc.layers[3].name, "Tone - Punch", "the group is above the top selected layer (lower active: {lower_active})");
    }
}

#[test]
fn a_selection_becomes_the_groups_mask_and_only_its_area_changes() {
    let mut s = rgb();
    let red = pixel(&s, 4, 4);
    s.execute("select.rect", json!({"x": 16, "y": 0, "width": 16, "height": 32, "antiAlias": false})).unwrap();
    let (past, _) = history(&s);

    apply(&mut s, "monochrome.plainGray").unwrap();

    let state = s.active().unwrap();
    assert!(state.doc.selection.is_none(), "the selection is dropped");
    assert_eq!(history(&s).0, past + 1, "in the same history state");
    let group = top(&s);
    let mask = group.mask.as_ref().unwrap();
    assert_eq!((mask.value(4, 4), mask.value(24, 4)), (0.0, 1.0), "the group's mask is the selection");
    assert!(group.children().unwrap().iter().all(white), "the masks of the layers inside stay white");
    assert_eq!(pixel(&s, 4, 4), red, "outside the selection nothing changes");
    let [r, g, b] = pixel(&s, 24, 4);
    assert!(r == g && g == b, "inside it the picture is gray: {:?}", [r, g, b]);

    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.selection.is_some(), "undo brings the selection back");
    assert_eq!(pixel(&s, 24, 4), red);
}

/// Whether `apply` is refused as disabled; a refusal must leave the layers and the history alone.
fn refused(s: &mut Session, preset: &str) -> bool {
    let before = s.active().map(|state| (state.doc.layers.clone(), state.history.past_len()));
    match apply(s, preset) {
        Err(EngineError::Disabled(..)) => {
            assert_eq!(s.active().map(|state| (state.doc.layers.clone(), state.history.past_len())), before, "{preset}: a refusal changes nothing");
            true
        }
        Err(other) => panic!("{preset}: refused as {other:?}"),
        Ok(_) => false,
    }
}

#[test]
fn no_document_takes_no_preset() {
    let mut s = crate::session();
    assert!(!s.is_enabled(APPLY));
    let listed = listed(&mut s);
    assert_eq!(listed.len(), PRESETS.len());
    assert!(listed.iter().all(|(_, available, reason)| !available && reason.as_deref() == Some("no document open")));
    assert!(apply(&mut s, "tone.punch").is_err());
}

#[test]
fn rgb_8_and_16_bit_take_every_preset_each_in_one_state() {
    for depth in [8, 16] {
        let mut s = session("rgb", depth);
        assert!(listed(&mut s).iter().all(|(_, available, reason)| *available && reason.is_none()), "{depth} bit");
        for preset in PRESETS {
            let (past, _) = history(&s);
            apply(&mut s, preset.id).unwrap_or_else(|e| panic!("{} at {depth} bit: {e}", preset.id));
            assert_eq!(history(&s), (past + 1, Some(format!("Applied Preset {}", preset.title()))));
            assert_eq!(top(&s).children().unwrap().len(), preset.steps.len(), "{}", preset.id);
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(s.active().unwrap().doc.layers.len(), 1, "{}", preset.id);
        }
    }
}

/// Whether the document's own commands add every adjustment layer of `preset`.
fn kinds_enabled(s: &Session, preset: &Preset) -> bool {
    preset.steps.iter().all(|step| s.is_enabled(&format!("layer.newAdjustmentLayer.{}", step.kind)))
}

#[test]
fn a_preset_with_a_disabled_adjustment_is_unavailable_and_refused() {
    let mut seen = 0;
    for (mode, depth) in [("rgb", 32), ("cmyk", 8), ("lab", 8), ("grayscale", 8), ("grayscale", 32)] {
        let mut s = session(mode, depth);
        let listed = listed(&mut s);
        let disabled: Vec<&Preset> = PRESETS.iter().filter(|preset| !kinds_enabled(&s, preset)).collect();
        for preset in disabled {
            seen += 1;
            let (_, available, reason) = listed.iter().find(|(id, ..)| id == preset.id).unwrap();
            assert!(!available && reason.is_some(), "{} in {mode} {depth}: listed as unavailable with its reason", preset.id);
            assert!(refused(&mut s, preset.id), "{} in {mode} {depth}", preset.id);
        }
    }
    assert!(seen > 0, "some mode disables some preset's adjustment");
    // Black & White is greyed in a Grayscale document, so its presets are too.
    let mut s = session("grayscale", 8);
    assert!(!s.is_enabled("layer.newAdjustmentLayer.blackWhite"));
    assert!(refused(&mut s, "monochrome.plainGray"));
}

#[test]
fn a_recipe_written_for_rgb_channels_is_unavailable_in_the_other_colour_modes() {
    let bound: Vec<&Preset> = PRESETS.iter().filter(|preset| preset.steps.iter().any(written_for_rgb)).collect();
    assert_eq!(bound.iter().map(|preset| preset.id).collect::<Vec<_>>(), ["tone.openShadows", "tone.matteFade", "stylized.channelSwap"]);
    for mode in ["cmyk", "lab", "grayscale"] {
        let mut s = session(mode, 8);
        // Curves itself is offered here: the recipe is what the mode does not take.
        assert!(s.is_enabled("layer.newAdjustmentLayer.curves"), "{mode}");
        assert!(refused(&mut s, "tone.openShadows"), "{mode}");
        let listed = listed(&mut s);
        for preset in PRESETS {
            let (_, available, _) = listed.iter().find(|(id, ..)| id == preset.id).unwrap();
            let expected = kinds_enabled(&s, preset) && !bound.contains(&preset);
            assert_eq!(*available, expected, "{} in {mode}", preset.id);
            assert_eq!(!refused(&mut s, preset.id), expected, "{} in {mode}: apply agrees with the list", preset.id);
            if expected {
                s.execute("edit.undo", json!({})).unwrap();
            }
        }
    }
    let mut s = session("cmyk", 8);
    assert!(listed(&mut s).iter().any(|(_, available, _)| *available), "CMYK takes some presets");
}

#[test]
fn bitmap_and_indexed_documents_take_no_preset() {
    let mut bitmap = session("bitmap", 1);
    let mut indexed = rgb();
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    for (name, s) in [("Bitmap", &mut bitmap), ("Indexed", &mut indexed)] {
        assert!(listed(s).iter().all(|(_, available, _)| !available), "{name}");
        assert!(!s.is_enabled(APPLY), "{name}: the command says so before it is called");
        for preset in PRESETS {
            assert!(refused(s, preset.id), "{name}: {}", preset.id);
        }
    }
}

#[test]
fn bad_params_are_errors_and_change_nothing() {
    let mut s = rgb();
    let (past, _) = history(&s);
    for params in [
        json!({}),
        json!({"preset": "tone.nope"}),
        json!({"preset": 3}),
        json!({"preset": null}),
        json!({"preset": ""}),
        json!({"preset": "tone.punch", "extra": 1}),
    ] {
        assert!(s.execute(APPLY, params.clone()).is_err(), "{params}");
        assert_eq!((s.active().unwrap().doc.layers.len(), history(&s).0), (1, past), "{params}");
    }
}

#[test]
fn list_names_every_preset_by_group_with_its_layers() {
    let mut s = rgb();
    let (past, _) = history(&s);
    let out = s.execute(LIST, json!({})).unwrap();
    assert_eq!(history(&s).0, past, "listing adds no history state");
    let groups = out["groups"].as_array().unwrap();
    assert_eq!(groups.iter().map(|group| group["name"].as_str().unwrap()).collect::<Vec<_>>(), GROUPS);
    let punch = groups[0]["presets"].as_array().unwrap().iter().find(|preset| preset["id"] == "tone.punch").unwrap();
    assert_eq!(punch["name"], "Punch");
    assert_eq!(punch["layers"][0], json!({"kind": "brightnessContrast", "params": {"contrast": 30}, "mode": "normal"}));
    let soft = find("tone.softContrast").unwrap();
    assert_eq!(soft.steps[0].blend.key(), groups[0]["presets"][1]["layers"][0]["mode"].as_str().unwrap());
}

#[test]
fn each_tile_picture_shows_its_preset_on_the_sample() {
    let side = 48;
    let sample = thumbnail(None, side).unwrap();
    assert_eq!(sample.len(), (side * side * 4) as usize);
    assert!(sample.as_chunks::<4>().0.iter().all(|px| px[3] == 255), "the sample is opaque");
    let mut pictures = vec![sample];
    for preset in PRESETS {
        let picture = thumbnail(Some(preset), side).unwrap();
        assert_eq!(picture.len(), (side * side * 4) as usize, "{}", preset.id);
        assert!(!pictures.contains(&picture), "{}: its picture differs from the sample and from the presets before it", preset.id);
        pictures.push(picture);
    }
    assert_eq!(thumbnail(None, 0).unwrap().len(), 4, "a side of 0 is one pixel");
    assert_eq!(thumbnail(None, u32::MAX).unwrap().len(), 512 * 512 * 4, "a huge side is capped");
}

/// A document of `mode` with a moved floating piece: the selection's pixels cut from the Background and moved.
fn with_floating_piece(mode: &str) -> Session {
    let mut s = session(mode, 8);
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 6, "dy": 3})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    s
}

/// Whether the call left the floating piece floating, and the document (pixels, selection) and the history as they were.
fn assert_still_floating(s: &Session, before: &crate::DocState, call: &str) {
    let after = s.active().unwrap();
    let (piece, kept) = (crate::float_cmds::floating(before).unwrap(), crate::float_cmds::floating(after).expect(call));
    assert_eq!((kept.layer, kept.offset, kept.moved), (piece.layer, piece.offset, piece.moved), "{call}: the piece floats where it was");
    assert!(std::sync::Arc::ptr_eq(&kept.parts, &piece.parts), "{call}");
    assert!(std::sync::Arc::ptr_eq(&after.doc, &before.doc), "{call}: pixels and selection are unchanged");
    assert_eq!(after.history.past_len(), before.history.past_len(), "{call}: no History step");
    assert_eq!(after.history.entries().last(), before.history.entries().last(), "{call}");
}

/// A refused Apply (an unknown or missing id, a preset the document does not take) is refused before the floating
/// piece drops, so the piece floats on and nothing changes.
#[test]
fn a_refused_apply_leaves_a_floating_piece_floating() {
    let mut s = with_floating_piece("rgb");
    let before = s.active().unwrap().clone();
    assert!(matches!(apply(&mut s, "tone.nope"), Err(EngineError::BadParams { .. })));
    assert_still_floating(&s, &before, "an unknown preset");
    assert!(matches!(s.execute(APPLY, json!({})), Err(EngineError::BadParams { .. })));
    assert_still_floating(&s, &before, "no preset");

    let mut s = with_floating_piece("grayscale");
    let before = s.active().unwrap().clone();
    assert!(matches!(apply(&mut s, "tone.openShadows"), Err(EngineError::Disabled(..))));
    assert_still_floating(&s, &before, "a preset written for RGB");
}

/// Listing the presets only reads the document: a floating piece floats on.
#[test]
fn listing_leaves_a_floating_piece_floating() {
    let mut s = with_floating_piece("rgb");
    let before = s.active().unwrap().clone();
    s.execute(LIST, json!({})).unwrap();
    assert_still_floating(&s, &before, "the list");
}

/// A document whose only leaf sits inside `groups` nested groups, the leaf active.
fn nested_in(groups: usize) -> Session {
    let mut s = rgb();
    let leaf = Layer::raster("Leaf", s.active().unwrap().doc.pixel_format());
    let leaf_id = leaf.id;
    let nested = (0..groups).fold(leaf, |l, _| Layer::group("N", vec![l]));
    let id = s.active().unwrap().doc.id;
    std::sync::Arc::make_mut(s.document_mut(id).unwrap().doc_mut()).layers.push(nested);
    s.execute("layer.select", json!({"layer": leaf_id.0})).unwrap();
    s
}

#[test]
fn a_layer_at_the_depth_limit_takes_no_preset_and_the_list_and_enabled_state_say_so() {
    let mut s = nested_in(photocraft_doc::MAX_GROUP_DEPTH);
    let before = history(&s);
    let Err(EngineError::Disabled(_, reason)) = apply(&mut s, "tone.punch") else { panic!("Apply is refused as disabled") };
    assert!(reason.contains("nested"), "the reason names the nesting: {reason}");
    assert_eq!(history(&s), before);
    assert!(listed(&mut s).iter().all(|(_, available, reason)| !available && reason.is_some()), "every tile is unavailable with a reason");
    assert!(!s.is_enabled(APPLY), "the command is not reported enabled while every call is refused");
}

#[test]
fn one_level_short_of_the_depth_limit_a_preset_still_applies() {
    let mut s = nested_in(photocraft_doc::MAX_GROUP_DEPTH - 1);
    assert!(s.is_enabled(APPLY));
    assert!(listed(&mut s).iter().all(|(_, available, _)| *available));
    apply(&mut s, "tone.punch").unwrap();
}

/// The depth of the group follows where it goes: beside a frame, not beside the frame's image.
#[test]
fn the_image_of_a_frame_at_the_depth_limit_counts_at_the_frame() {
    let mut s = rgb();
    let image = Layer::raster("Image", s.active().unwrap().doc.pixel_format());
    let image_id = image.id;
    let mut frame = Layer::group("Frame", vec![image]);
    frame.frame = Some(Box::new(photocraft_doc::Frame { path: photocraft_doc::Path::default(), transform: photocraft_geom::Affine::IDENTITY, stroke: None }));
    // The frame sits MAX_GROUP_DEPTH levels down, so its image sits one deeper.
    let nested = (0..photocraft_doc::MAX_GROUP_DEPTH - 1).fold(frame, |l, _| Layer::group("N", vec![l]));
    let id = s.active().unwrap().doc.id;
    std::sync::Arc::make_mut(s.document_mut(id).unwrap().doc_mut()).layers.push(nested);
    s.execute("layer.select", json!({"layer": image_id.0})).unwrap();
    let path = s.active().unwrap().doc.path_of(image_id).unwrap();
    assert_eq!(path.len(), photocraft_doc::MAX_GROUP_DEPTH + 1);
    assert!(listed(&mut s).iter().all(|(_, available, _)| *available), "the group goes beside the frame, within the limit");
    apply(&mut s, "tone.punch").unwrap();
}

#[test]
fn a_hidden_or_locked_active_layer_still_takes_presets_as_new_group_does() {
    let mut s = rgb();
    let id = s.execute("layer.new.layer", json!({"name": "ghost"})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.toggleLockTransparency", json!({})).unwrap();
    assert!(listed(&mut s).iter().all(|(_, available, _)| *available), "locked");
    s.execute("layer.hideLayers", json!({"layer": id})).unwrap();
    assert!(s.is_enabled("layer.new.group"));
    assert!(listed(&mut s).iter().all(|(_, available, _)| *available), "hidden");
    apply(&mut s, "tone.punch").unwrap();
}
